// non-lean-yet

use super::*;
use serde_json::json;

#[test]
fn malformed_draft_payload_returns_an_error() {
    let mut form = composer("ana", "Donation");
    form.data = json!(["not a draft"]);

    assert_eq!(
        form.payload(),
        Err("Transfer draft must be an object".into())
    );
}

#[test]
fn counterparty_prefill_requires_one_distinct_other_person() {
    for (invitees, receiver) in [
        (json!(["beto", "beto"]), "beto"),
        (json!(["beto", "clara"]), ""),
    ] {
        let mut form = composer("ana", "Donation");
        form.step = Some(2);
        form.data["invitees"] = invitees;

        fields::composer_fields(&mut form);

        assert_eq!(
            form.data["promises"][0]["item"]["exchange"]["receiver"],
            receiver
        );
    }
}

#[test]
fn reopening_a_draft_preserves_retry_identity_until_the_payload_changes() {
    let mut form = composer("ana", "Donation");
    fields::composer_fields(&mut form);
    form.fields
        .iter_mut()
        .find(|f| f.path == "/head")
        .unwrap()
        .value = "Garden tools".into();
    form.commit_fields().unwrap();
    let mut reopened: Form = serde_json::from_value(json!(form)).unwrap();
    fields::composer_fields(&mut reopened);
    reopened.commit_fields().unwrap();
    assert_eq!(reopened.data["head"], "Garden tools");
    assert_eq!(reopened.request_id, form.request_id);
    reopened
        .fields
        .iter_mut()
        .find(|f| f.path == "/head")
        .unwrap()
        .value = "Spade".into();
    reopened.commit_fields().unwrap();
    assert_ne!(reopened.request_id, form.request_id);
}
