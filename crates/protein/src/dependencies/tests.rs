use nucleus::{Cause, CauseKind, NewFact, execution::now, fact::seal};
use serde_json::json;

use super::*;
use crate::{FactsInclude, Order, Predicate};

fn records(filter: Vec<Predicate>, fields: &[&str], order: Vec<Order>) -> Protein {
    Protein {
        source: Source::Record,
        filter,
        fields: Some(fields.iter().map(|field| (*field).to_string()).collect()),
        include: Include::default(),
        aggregate: None,
        order,
        limit: None,
    }
}

fn fact(record: &str, payload: Option<serde_json::Value>) -> Fact {
    let mut draft = NewFact::quantity_f64(record, 0.0, Cause::user_edit());
    draft.payload = payload.map(|payload| payload.to_string());
    seal(draft, "genesis", now())
}

fn title_edit(record: &str) -> Fact {
    fact(record, Some(json!({"collab": true})))
}

fn property_edit(record: &str, property: &str) -> Fact {
    fact(
        record,
        Some(json!({"change_id": "c_1", "changes": [{"property": property, "value": {}}]})),
    )
}

#[test]
fn a_title_edit_reaches_only_queries_that_hold_the_record_or_filter_on_text() {
    let edit = Change::of_facts(&[title_edit("r_a")]);
    let page = Footprint::of(
        &records(
            vec![Predicate::KindEq("task".into())],
            &["uid", "head"],
            vec![],
        ),
        None,
    );
    assert_eq!(
        page.effect(&edit, |record| record == "r_a"),
        Effect::Place(vec!["r_a".into()], TitleOrder::Default)
    );
    assert_eq!(page.effect(&edit, |_| false), Effect::None);
    let mut first_page = records(
        vec![Predicate::KindEq("task".into())],
        &["uid", "head"],
        vec![],
    );
    first_page.limit = Some(200);
    assert_eq!(
        Footprint::of(&first_page, None).effect(&edit, |record| record == "r_a"),
        Effect::Full
    );
    let by_title = Footprint::of(
        &records(vec![], &["uid", "head"], vec![Order::Desc("head".into())]),
        None,
    );
    assert_eq!(
        by_title.effect(&edit, |_| true),
        Effect::Place(vec!["r_a".into()], TitleOrder::Head { descending: true })
    );
    let untitled = Footprint::of(&records(vec![], &["uid", "quantity"], vec![]), None);
    assert_eq!(untitled.effect(&edit, |_| true), Effect::Full);
    let search = Footprint::of(
        &records(
            vec![Predicate::TextContains("milk".into())],
            &["uid"],
            vec![],
        ),
        None,
    );
    assert_eq!(search.effect(&edit, |_| false), Effect::Full);
    let other = Footprint::of(
        &records(
            vec![Predicate::UidEq("r_b".into())],
            &["uid", "head", "body"],
            vec![],
        ),
        None,
    );
    assert_eq!(other.effect(&edit, |record| record == "r_b"), Effect::None);
    let own = Footprint::of(
        &records(
            vec![Predicate::UidEq("r_a".into())],
            &["uid", "head", "body"],
            vec![],
        ),
        None,
    );
    assert_eq!(
        own.effect(&edit, |record| record == "r_a"),
        Effect::Rows(vec!["r_a".into()])
    );
    let quantities = Footprint::of(
        &records(
            vec![Predicate::UidEq("r_a".into())],
            &["uid", "quantity"],
            vec![],
        ),
        None,
    );
    assert_eq!(quantities.effect(&edit, |_| true), Effect::None);
}

#[test]
fn property_edits_reread_rows_unless_they_decide_membership_or_order() {
    let due = Change::of_facts(&[property_edit("r_a", "work.due")]);
    let shown = Footprint::of(
        &records(
            vec![Predicate::KindEq("task".into())],
            &["uid", "due_date"],
            vec![],
        ),
        None,
    );
    assert_eq!(
        shown.effect(&due, |_| true),
        Effect::Rows(vec!["r_a".into()])
    );
    assert_eq!(shown.effect(&due, |_| false), Effect::None);
    let sorted = Footprint::of(
        &records(
            vec![],
            &["uid", "head"],
            vec![Order::Asc("due_date".into())],
        ),
        None,
    );
    assert_eq!(sorted.effect(&due, |_| true), Effect::Full);
    assert_eq!(sorted.effect(&due, |_| false), Effect::None);
    let mut first_ten = sorted.clone();
    first_ten.limited = true;
    assert_eq!(first_ten.effect(&due, |_| false), Effect::Full);
    let filtered = Footprint::of(
        &records(
            vec![Predicate::WorkDate {
                field: WorkDateField::Due,
                op: DateComparison::Exists,
                value: None,
            }],
            &["uid"],
            vec![],
        ),
        None,
    );
    assert_eq!(filtered.effect(&due, |_| false), Effect::Full);
    let quantity = Change::of_facts(&[property_edit("r_a", "quantity")]);
    assert_eq!(shown.effect(&quantity, |_| true), Effect::None);
    let slug = Change::of_facts(&[property_edit("r_a", "slug")]);
    assert_eq!(shown.effect(&slug, |_| false), Effect::Full);
}

#[test]
fn unknown_facts_scoped_reads_and_includes_affect_everything() {
    let page = Footprint::of(
        &records(
            vec![Predicate::KindEq("task".into())],
            &["uid", "head"],
            vec![],
        ),
        None,
    );
    for unknown in [
        fact("r_a", None),
        fact("r_a", Some(json!({"created": true}))),
        fact("r_a", Some(json!({"collab": true, "extra": 1}))),
        fact(
            "r_a",
            Some(json!({"change_id": "c", "changes": [{"value": 1}]})),
        ),
        fact("", Some(json!({"collab": true}))),
    ] {
        let change = Change::of_facts(&[title_edit("r_b"), unknown]);
        assert!(change.is_everything());
        assert_eq!(page.effect(&change, |_| false), Effect::Full);
    }
    let edit = Change::of_facts(&[title_edit("r_a")]);
    let scoped = Footprint::of(
        &records(vec![Predicate::KindEq("task".into())], &["uid"], vec![]),
        Some("person"),
    );
    assert_eq!(scoped.effect(&edit, |_| false), Effect::Full);
    let mut with_facts = records(vec![], &["uid", "facts"], vec![]);
    with_facts.include.facts = Some(FactsInclude { limit: 10 });
    assert!(Footprint::of(&with_facts, None).is_opaque());
    let unknown_field = Footprint::of(&records(vec![], &["uid", "mystery"], vec![]), None);
    assert_eq!(unknown_field.effect(&edit, |_| false), Effect::Full);
    let everything = records(vec![], &[], vec![]);
    let all_fields = Footprint::of(
        &Protein {
            fields: None,
            ..everything
        },
        None,
    );
    assert_eq!(all_fields.effect(&edit, |_| false), Effect::Full);
}

#[test]
fn assertion_and_text_facts_with_an_agent_origin_are_understood() {
    let mut stamped = title_edit("r_a");
    stamped.payload =
        Some(json!({"collab": true, "fiote": {"agent": "a", "thread": "t"}}).to_string());
    stamped.cause = Cause {
        kind: CauseKind::Fiote,
        uid: Some("t".into()),
    };
    let change = Change::of_facts(&[stamped]);
    assert!(!change.is_everything());
    assert_eq!(
        change.records().collect::<Vec<_>>(),
        [("r_a", Props::HEAD | Props::BODY | Props::UPDATED)]
    );
    let moved = Change::of_facts(&[
        fact(
            "r_a",
            Some(
                json!({"change_id": "c", "state": "saved", "changed": true, "assertion": "a_1", "operation": "add"}),
            ),
        ),
        fact(
            "r_column",
            Some(
                json!({"change_id": "c", "state": "saved", "changed": true, "assertion": "a_1", "operation": "add"}),
            ),
        ),
    ]);
    let kanban = Footprint::of(
        &records(
            vec![Predicate::ConceptIn("todo".into())],
            &["uid", "head"],
            vec![],
        ),
        None,
    );
    assert_eq!(kanban.effect(&moved, |_| false), Effect::Full);
    let plain = Footprint::of(
        &records(
            vec![Predicate::KindEq("plain".into())],
            &["uid", "head"],
            vec![],
        ),
        None,
    );
    assert_eq!(plain.effect(&moved, |_| false), Effect::None);
    assert_eq!(plain.effect(&moved, |record| record == "r_a"), Effect::None);
}

#[test]
fn title_orders_compare_as_the_record_source_sorts() {
    let rows = [
        json!({"uid": "r_2", "head": "beta"}),
        json!({"uid": "r_1", "head": "Beta"}),
        json!({"uid": "r_3", "head": "alpha"}),
        json!({"uid": "r_0", "head": "Beta"}),
    ];
    let mut default: Vec<_> = rows.iter().collect();
    default.sort_by(|left, right| TitleOrder::Default.compare(left, right));
    let uids: Vec<_> = default
        .iter()
        .map(|row| row["uid"].as_str().unwrap())
        .collect();
    assert_eq!(uids, ["r_3", "r_0", "r_1", "r_2"]);
    let mut explicit: Vec<_> = rows.iter().collect();
    explicit.sort_by(|left, right| TitleOrder::Head { descending: false }.compare(left, right));
    let uids: Vec<_> = explicit
        .iter()
        .map(|row| row["uid"].as_str().unwrap())
        .collect();
    assert_eq!(uids, ["r_0", "r_1", "r_3", "r_2"]);
}

#[test]
fn many_changed_rows_run_the_query_again() {
    let page = Footprint::of(&records(vec![], &["uid", "due_date"], vec![]), None);
    let facts: Vec<_> = (0..=MAX_ROW_REREAD)
        .map(|index| property_edit(&format!("r_{index}"), "work.due"))
        .collect();
    assert_eq!(
        page.effect(&Change::of_facts(&facts[..MAX_ROW_REREAD]), |_| true),
        Effect::Rows(
            (0..MAX_ROW_REREAD)
                .map(|index| format!("r_{index}"))
                .collect()
        )
    );
    assert_eq!(
        page.effect(&Change::of_facts(&facts), |_| true),
        Effect::Full
    );
}
