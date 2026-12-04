//! Grouped and date-ordered revisioned subscriptions: the Cell supplies every
//! row's groups and the page order, so a consumer holding one page can group it.

#![cfg(test)]

use std::sync::Arc;

use engine::{
    Engine,
    actions::Action,
    record_change::{Mutation, Request, WorkField},
};
use nucleus::rows::{Arrange, Demand, GroupAxis, Mirror, Nearest, key_of};
use protein::Protein;
use serde_json::{Value, json};
use transport::{ClientMessage, LaneHub, ServerMessage, Session, SyncEvent};

async fn create(engine: &Engine, head: &str, quantity: f64) -> String {
    engine
        .act(
            Action::CreateRecord {
                slug: None,
                kind: nucleus::RecordKind::Plain,
                head: head.into(),
                body: String::new(),
                quantity,
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap()
}

async fn set_due(engine: &Engine, record: &str, date: &str) -> Vec<nucleus::Fact> {
    engine
        .change_record(
            Request {
                id: nucleus::new_uid("op"),
                record_uid: record.into(),
                mutation: Mutation::Work {
                    field: WorkField::Due,
                    value: json!(date),
                },
            },
            None,
        )
        .await
        .unwrap()
        .facts
}

fn apply(mirror: &mut Mirror, messages: &[ServerMessage]) {
    for message in messages {
        match message {
            ServerMessage::RowSnapshot { snapshot, .. } => mirror.apply_snapshot(snapshot),
            ServerMessage::RowDelta { delta, .. } => mirror.apply_delta(delta).unwrap(),
            other => panic!("unexpected {other:?}"),
        }
    }
}

/// The page order the product computes from whole rows: by vertical group,
/// then horizontal group, then the query's order; "Unset" last.
fn product_order(rows: &[Value]) -> Vec<String> {
    let due = |row: &Value| row["due_date"].as_str().map(str::to_owned);
    let quantity = |row: &Value| {
        row["quantity"]
            .as_str()
            .unwrap_or_default()
            .parse::<f64>()
            .unwrap()
    };
    let mut indexed: Vec<(usize, &Value)> = rows.iter().enumerate().collect();
    indexed.sort_by(|(left_index, left), (right_index, right)| {
        let vertical = match (due(left), due(right)) {
            (Some(left), Some(right)) => left.cmp(&right),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        };
        vertical
            .then(quantity(left).total_cmp(&quantity(right)))
            .then(left_index.cmp(right_index))
    });
    indexed
        .into_iter()
        .map(|(_, row)| row["uid"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_grouped_page_is_cut_from_the_grouped_order_and_follows_changes() {
    let engine = Arc::new(Engine::open_memory().await.unwrap());
    let mut ids = Vec::new();
    for index in 0..30 {
        ids.push(
            create(
                &engine,
                &format!("Grouped {index:02}"),
                f64::from(index % 3),
            )
            .await,
        );
    }
    for (index, id) in ids.iter().enumerate() {
        if index % 4 != 3 {
            set_due(&engine, id, &format!("2026-12-{:02}", 1 + index % 5)).await;
        }
    }
    let query: Protein = serde_json::from_value(json!({
        "source": "record", "where": [{"text_contains": "grouped"}],
        "fields": ["uid", "head"]
    }))
    .unwrap();
    let arrange = Arrange {
        horizontal: Some(GroupAxis {
            property: "quantity".into(),
            descending: false,
        }),
        vertical: Some(GroupAxis {
            property: "due_date".into(),
            descending: false,
        }),
        ..Arrange::default()
    };
    let mut session = Session::local(engine.clone(), Arc::new(LaneHub::new()), "grouped");
    let mut mirror = Mirror::new();
    let replies = session
        .handle(ClientMessage::Watch {
            id: "area".into(),
            protein: query.clone(),
            demand: Demand {
                window: Some(0..10),
                fields: Some(Arc::from(["uid".to_string(), "head".to_string()])),
                ..Demand::everything()
            },
            arrange: Some(arrange.clone()),
        })
        .await;
    apply(&mut mirror, &replies);
    let mut whole = query.clone();
    whole.fields = Some(vec![
        "uid".into(),
        "head".into(),
        "quantity".into(),
        "due_date".into(),
    ]);
    let rows = protein::execute(&engine.store, &whole).await.unwrap();
    let order = product_order(&rows);
    let keys: Vec<_> = order.iter().map(|uid| key_of(uid)).collect();
    assert_eq!(
        mirror.keys(),
        keys.as_slice(),
        "every key in the grouped order"
    );
    let page: Vec<_> = mirror
        .rows()
        .map(|row| row.id.as_deref().unwrap().to_owned())
        .collect();
    assert_eq!(
        page,
        order[..10],
        "the first page is cut from the grouped order"
    );
    let axes = mirror.axes().unwrap();
    let vertical: Vec<_> = axes
        .vertical
        .as_ref()
        .unwrap()
        .groups
        .iter()
        .map(|group| group.title.as_str())
        .collect();
    assert_eq!(
        vertical,
        [
            "2026-12-01",
            "2026-12-02",
            "2026-12-03",
            "2026-12-04",
            "2026-12-05",
            "Unset"
        ]
    );
    let unset = axes.vertical.as_ref().unwrap().groups[5].id;
    let missing = ids[3].as_str();
    assert_eq!(mirror.group(key_of(missing)).unwrap().vertical, Some(unset));

    let facts = set_due(&engine, missing, "2026-12-01").await;
    let replies = session.on_sync_event(SyncEvent::Facts(facts)).await;
    let [ServerMessage::RowDelta { delta, .. }] = replies.as_slice() else {
        panic!("one delta: {replies:?}");
    };
    assert!(!delta.list.is_empty(), "the card moves to its new group");
    assert!(
        delta
            .groups
            .as_ref()
            .is_some_and(|groups| !groups.cells.is_empty())
    );
    apply(&mut mirror, &replies);
    let rows = protein::execute(&engine.store, &whole).await.unwrap();
    let keys: Vec<_> = product_order(&rows).iter().map(|uid| key_of(uid)).collect();
    assert_eq!(mirror.keys(), keys.as_slice());
    let first_group = mirror.axes().unwrap().vertical.as_ref().unwrap().groups[0].id;
    assert_eq!(
        mirror.group(key_of(missing)).unwrap().vertical,
        Some(first_group)
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nearest_date_order_takes_today_as_a_parameter_and_answers_with_moves() {
    let engine = Arc::new(Engine::open_memory().await.unwrap());
    let mut ids = Vec::new();
    for (index, date) in ["2026-11-20", "2026-11-25", "2026-12-05", "2026-11-23"]
        .iter()
        .enumerate()
    {
        let id = create(&engine, &format!("Dated {index}"), 0.0).await;
        set_due(&engine, &id, date).await;
        ids.push(id);
    }
    ids.push(create(&engine, "Dated without", 0.0).await);
    let query: Protein = serde_json::from_value(json!({
        "source": "record", "where": [{"text_contains": "dated"}], "fields": ["uid", "head"]
    }))
    .unwrap();
    let nearest = |today: &str| Arrange {
        nearest: Some(serde_json::from_value::<Nearest>(json!({"today": today})).unwrap()),
        ..Arrange::default()
    };
    let mut session = Session::local(engine.clone(), Arc::new(LaneHub::new()), "dated");
    let mut mirror = Mirror::new();
    let replies = session
        .handle(ClientMessage::Watch {
            id: "dated".into(),
            protein: query,
            demand: Demand::everything(),
            arrange: Some(nearest("2026-11-24")),
        })
        .await;
    apply(&mut mirror, &replies);
    let order = |mirror: &Mirror| -> Vec<usize> {
        mirror
            .keys()
            .iter()
            .map(|key| ids.iter().position(|id| key_of(id) == *key).unwrap())
            .collect()
    };
    assert_eq!(
        order(&mirror),
        [3, 1, 0, 2, 4],
        "a day either side; the earlier first"
    );
    let replies = session
        .handle(ClientMessage::Arrange {
            id: "dated".into(),
            arrange: Some(nearest("2026-12-04")),
        })
        .await;
    let [ServerMessage::RowDelta { delta, .. }] = replies.as_slice() else {
        panic!("the moves: {replies:?}");
    };
    assert!(delta.rows.is_empty() && delta.patches.is_empty() && !delta.list.is_empty());
    apply(&mut mirror, &replies);
    assert_eq!(order(&mirror), [2, 1, 3, 0, 4]);
}
