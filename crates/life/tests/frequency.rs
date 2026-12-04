//! The Frequency Castle on the stage double (parity F): rows from the live list, the filter, the
//! countdown that ticks only for rows with a beat, creating and editing through the form, deleting
//! after a question — a change shown at once and answered by its own receipt. Written in round 4
//! and not yet run (the owner's order of 28 November).

mod common;

use common::{pass, receipt, row, setup, snapshot};
use lince_content::bus::{Request, Value};
use lince_content::harness::StageDouble;
use lince_content::rows::Role;
use lince_content::vocab::Lod;
use lince_life::actions::LifeAction;
use lince_life::frequency::{self, FrequencyDef};
use lince_life::{Kind, Life};
use serde_json::json;

const SUB: u32 = 90;

fn data(schedule: &str, next_at_ms: Option<i64>, slug: &str, name: &str) -> Value {
    let edit = json!({"uid": format!("r_{slug}"), "revision": 3, "original": {"slug": slug}, "fields": [slug, name, "1 minute", "2026-11-27T10:01:00.000Z"], "original_fields": [slug, name, "1 minute", "2026-11-27T10:01:00.000Z"], "cadence_editable": true, "weekdays": [], "original_weekdays": []});
    Value::Text(json!({"name": name, "revision": 3, "status": "active", "schedule": schedule, "next_at_ms": next_at_ms, "next": next_at_ms.map(|_| "2026-11-27 10:01:00.000 +00:00"), "edit": edit, "edit_date": "2026-11-27T10:01:00.000Z", "zone": null}).to_string().into())
}

fn castle() -> (StageDouble, Life, common::FakeClock) {
    let (mut d, life, clock) = setup();
    d.w().add_item(
        1,
        "Frequency",
        life.builder(Kind::Frequency(FrequencyDef {
            sub: SUB,
            ..Default::default()
        })),
    );
    d.place(1, [0.0, 0.0], frequency::SIZE, Lod::Live);
    d.pump();
    let now = clock.now();
    let f = |id: u64, slug: &str, name: &str, quantity: f64, next: Option<i64>| {
        row(
            id,
            &[
                ("slug", Value::Text(slug.into())),
                ("quantity", Value::Float(quantity)),
                ("life_data", data("Every 1 minute", next, slug, name)),
            ],
        )
    };
    snapshot(
        &mut d,
        SUB,
        1,
        vec![
            f(
                21,
                "practice-clock",
                "A one-minute practice clock",
                1.0,
                Some(now + 60_000),
            ),
            f(22, "weekly", "Weekly review", 0.0, None),
        ],
    );
    d.pump();
    d.attach();
    (d, life, clock)
}

fn changes(d: &StageDouble) -> Vec<(Option<u64>, String, serde_json::Value, u64)> {
    d.c.w
        .store
        .out
        .iter()
        .filter_map(|r| match r {
            Request::Action { id, record, action } => match LifeAction::parse(action) {
                Some(LifeAction::Do { what, form }) => Some((*record, what.to_string(), form, *id)),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

fn text(d: &mut StageDouble, role: Role, name: &str) -> Option<String> {
    d.attach();
    d.find(role, name)
        .and_then(|n| d.c.w.text_of(n))
        .map(|t| t.to_string())
}

#[test]
fn rows_come_from_the_live_list_and_only_a_row_with_a_beat_ticks() {
    let (mut d, life, clock) = castle();
    assert!(d.c.w.store.out.iter().any(|r| matches!(r, Request::Subscribe { sub: SUB, query, .. } if &**query == "life rows frequencies: ")), "F7");
    assert_eq!(
        text(
            &mut d,
            Role::Label,
            "Schedule of A one-minute practice clock"
        )
        .as_deref(),
        Some("Every 1 minute | Next: 2026-11-27 10:01:00.000 +00:00 · 0d 00h 01m 00s")
    );
    assert_eq!(
        text(&mut d, Role::Label, "Schedule of Weekly review").as_deref(),
        Some("Every 1 minute | Next: No scheduled beat")
    );
    assert!(
        d.find(Role::Image, "Active").is_some()
            && d.find(Role::Image, "Inactive · quantity 0").is_some(),
        "F15 changed: the circle says what it means"
    );
    assert!(
        life.clock().armed(),
        "a shown countdown keeps the second armed"
    );
    pass(&mut d, &clock, 1_000);
    assert_eq!(
        text(
            &mut d,
            Role::Label,
            "Schedule of A one-minute practice clock"
        )
        .as_deref(),
        Some("Every 1 minute | Next: 2026-11-27 10:01:00.000 +00:00 · 0d 00h 00m 59s")
    );
    let f = d
        .find(Role::TextInput, "Filter frequencies")
        .expect("the filter");
    d.w().set_field_text(f, "weekly");
    d.pump();
    d.attach();
    assert!(
        d.find(Role::Button, "Edit Weekly review").is_some()
            && d.find(Role::Button, "Edit A one-minute practice clock")
                .is_none()
    );
}

#[test]
fn a_new_draft_is_sent_as_it_is_and_its_receipt_closes_it() {
    let (mut d, _life, _clock) = castle();
    d.click(Role::Button, "New frequency").unwrap();
    d.pump();
    d.attach();
    for (name, value) in [("Name", "Daily review"), ("Slug", "daily")] {
        let f = d
            .find(Role::TextInput, name)
            .unwrap_or_else(|| panic!("{name}"));
        d.w().set_field_text(f, value);
    }
    d.click(Role::Button, "Mon").unwrap();
    d.pump();
    d.click(Role::Button, "Create").unwrap();
    d.pump();
    let sent = changes(&d);
    let (record, what, form, id) = sent.last().cloned().expect("the draft was sent");
    assert_eq!(
        (record, what.as_str()),
        (None, frequency::SAVE),
        "F30: a new frequency"
    );
    assert_eq!(form["fields"][0], "daily");
    assert_eq!(form["fields"][1], "Daily review");
    assert_eq!(form["fields"][2], "1 minute", "F26");
    assert_eq!(form["weekdays"], json!(["monday"]), "F35");
    receipt(
        &mut d,
        2,
        id,
        Some("conflict: Editing a frequency requires its current revision"),
    );
    d.pump();
    assert_eq!(
        text(&mut d, Role::Label, "status").as_deref(),
        Some("Editing a frequency requires its current revision")
    );
    assert!(d.find(Role::Button, "Create").is_some());
    d.click(Role::Button, "Create").unwrap();
    d.pump();
    let id = changes(&d).last().map(|c| c.3).expect("sent again");
    receipt(&mut d, 3, id, None);
    d.pump();
    d.attach();
    assert!(
        d.find(Role::Button, "Create").is_none() && d.find(Role::Button, "New frequency").is_some(),
        "F49: the draft closes when it is saved"
    );
}

#[test]
fn editing_starts_from_the_rows_draft_and_one_draft_is_open_at_a_time() {
    let (mut d, _life, _clock) = castle();
    d.click(Role::Button, "Edit Weekly review").unwrap();
    d.pump();
    d.attach();
    let name = d.find(Role::TextInput, "Name").expect("the name");
    assert_eq!(d.c.w.field_text(name), Some("Weekly review"), "F40");
    d.click(Role::Button, "Edit A one-minute practice clock")
        .unwrap();
    d.pump();
    assert_eq!(
        text(&mut d, Role::Label, "status").as_deref(),
        Some("Save or cancel this draft first")
    );
    d.w().set_field_text(name, "Weekly planning");
    d.pump();
    d.click(Role::Button, "Save").unwrap();
    d.pump();
    let (record, what, form, _) = changes(&d).last().cloned().expect("the edit was sent");
    assert_eq!(
        (record, what.as_str()),
        (Some(22), frequency::SAVE),
        "on the frequency it edits"
    );
    assert_eq!(
        (
            form["uid"].as_str(),
            form["revision"].as_i64(),
            form["fields"][1].as_str()
        ),
        (Some("r_weekly"), Some(3), Some("Weekly planning")),
        "F47: at the revision it opened"
    );
}

#[test]
fn a_confirmed_deletion_waits_for_its_receipt_and_a_refusal_keeps_the_question() {
    let (mut d, _life, _clock) = castle();
    d.click(Role::Button, "Delete Weekly review").unwrap();
    d.pump();
    d.attach();
    assert!(
        d.find(Role::Button, "Confirm delete").is_some()
            && d.find(Role::Button, "Keep frequency").is_some(),
        "F52"
    );
    d.click(Role::Button, "Confirm delete").unwrap();
    d.pump();
    d.attach();
    assert!(
        d.find(Role::Button, "Edit Weekly review").is_some()
            && d.find(Role::Button, "Confirm delete").is_some(),
        "F54: the row and its question stay until the receipt"
    );
    let (record, what, _, id) = changes(&d).last().cloned().expect("the deletion was sent");
    assert_eq!((record, what.as_str()), (Some(22), frequency::DELETE));
    receipt(
        &mut d,
        2,
        id,
        Some("conflict: encountered unexpected or invalid data: a rule still reads that frequency"),
    );
    d.pump();
    d.attach();
    assert_eq!(
        text(&mut d, Role::Label, "status").as_deref(),
        Some("a rule still reads that frequency"),
        "F55 changed: the plain reason"
    );
    assert!(
        d.find(Role::Button, "Confirm delete").is_some(),
        "F55: the question is left open"
    );
    d.click(Role::Button, "Confirm delete").unwrap();
    d.pump();
    let id = changes(&d).last().map(|c| c.3).expect("sent again");
    receipt(&mut d, 3, id, None);
    d.pump();
    d.attach();
    assert!(
        d.find(Role::Button, "Confirm delete").is_none(),
        "the receipt closes the question"
    );
    assert_eq!(
        text(&mut d, Role::Label, "status").as_deref(),
        Some("Frequency deleted")
    );
}

#[test]
fn the_list_shows_twenty_frequencies_a_page() {
    let (mut d, _life, clock) = castle();
    let rows = (0..45)
        .map(|i| {
            row(
                100 + i,
                &[
                    ("slug", Value::Text(format!("f{i:02}").into())),
                    ("quantity", Value::Float(1.0)),
                    (
                        "life_data",
                        data(
                            "Every 1 minute",
                            Some(clock.now() + 60_000),
                            &format!("f{i:02}"),
                            &format!("Frequency {i:02}"),
                        ),
                    ),
                ],
            )
        })
        .collect();
    snapshot(&mut d, SUB, 2, rows);
    d.pump();
    d.attach();
    assert!(
        d.find(Role::Button, "Edit Frequency 19").is_some()
            && d.find(Role::Button, "Edit Frequency 20").is_none(),
        "F24: twenty a page"
    );
    assert!(
        d.find(Role::Label, "Page 1 / 3").is_some() && d.find(Role::Button, "Previous").is_none()
    );
    let mut pressed = false;
    for _ in 0..40 {
        d.attach();
        if d.click(Role::Button, "Next").is_ok() {
            pressed = true;
            break;
        }
        d.wheel([470.0, 400.0], 96.0);
        d.pump();
    }
    assert!(pressed, "\"Next\" came into view");
    d.pump();
    d.attach();
    assert!(
        d.find(Role::Button, "Edit Frequency 20").is_some()
            && d.find(Role::Button, "Edit Frequency 19").is_none()
    );
    assert!(
        d.find(Role::Label, "Page 2 / 3").is_some() && d.find(Role::Button, "Previous").is_some()
    );
    let f = d
        .find(Role::TextInput, "Filter frequencies")
        .expect("the filter");
    d.w().set_field_text(f, "frequency");
    d.pump();
    d.attach();
    assert!(d.find(Role::Label, "Page 1 / 3").is_some());
}
