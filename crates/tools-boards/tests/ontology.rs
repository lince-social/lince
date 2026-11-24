//! The ontology (O1–O83, Knowledge sources excepted) through the stage double and the protocol.

mod common;

use common::{row, snapshot};
use lince_content::bus::{Request, Value};
use lince_content::harness::{StageDouble, Wait};
use lince_content::rows::Role;
use lince_content::vocab::Lod;
use lince_tools_boards::ontology::{OntologyDef, ACYCLIC, PERMANENT};
use lince_tools_boards::outbox::Action;
use lince_tools_boards::{Boards, Kind};
use std::sync::Arc;

const SUB: u32 = 120;

fn t(s: &str) -> Value {
    Value::Text(s.into())
}

fn ids(v: &[u64]) -> Value {
    Value::Ids(Arc::from(v.to_vec()))
}

fn place(d: &mut StageDouble, b: &Boards) {
    d.w().add_item(1, "Ontology", b.builder(Kind::Ontology(OntologyDef { sub: SUB })));
    d.place(1, [0.0, 0.0], [900.0, 900.0], Lod::Live);
    d.pump();
    d.attach();
    snapshot(d, SUB, 1, vec![row(1, &[("name", t("Local")), ("visibility", t("private")), ("permanent", Value::Bool(true)), ("concept_count", Value::Int(2))]), row(2, &[("name", t("Kitchen")), ("visibility", t("public"))])]);
    // A tree: place > city > (district), and "district" also under "zone".
    snapshot(d, SUB + 1, 1, vec![row(10, &[("name", t("place")), ("linguas", ids(&[1]))]), row(11, &[("name", t("city")), ("parents", ids(&[10])), ("linguas", ids(&[1]))]), row(12, &[("name", t("district")), ("parents", ids(&[11, 13]))]), row(13, &[("name", t("zone"))])]);
    d.pump();
}

fn tab(d: &mut StageDouble, name: &str) {
    d.click(Role::Button, name).unwrap();
}

#[test]
fn vocabularies_list_create_rename_and_refuse_the_permanent_one() {
    let (mut d, b) = common::setup();
    place(&mut d, &b);
    // O2, O3: the tabs and the status.
    for n in ["Vocabularies", "Concepts and hierarchy", "Record assertions", "Terms and translations", "Record history"] {
        d.wait(Wait::Visible(Role::Button, n.into()), 3).unwrap();
    }
    d.wait(Wait::Value(Role::Label, "status".into(), "Live".into()), 3).unwrap();
    // O22, O23: a row per Lingua with its description.
    d.wait(Wait::Visible(Role::Button, "Local".into()), 3).unwrap();
    d.wait(Wait::Visible(Role::Label, "private · 2 concepts · 0 Organs · permanent".into()), 3).unwrap();
    // O26: Local cannot be deleted.
    d.click(Role::Button, "Local").unwrap();
    d.click(Role::Button, "Delete selected").unwrap();
    d.wait(Wait::Value(Role::Label, "status".into(), PERMANENT.into()), 3).unwrap();
    // O24: Create, shown at once as "saving".
    d.click(Role::TextInput, "Name (for create or rename)").unwrap();
    d.text("Garden");
    d.click(Role::Button, "Create").unwrap();
    d.wait(Wait::Visible(Role::Label, "Garden · saving".into()), 3).unwrap();
    assert!(matches!(&b.outbox().take()[0].1, Action::CreateLingua { name } if &**name == "Garden"));
    // O25: rename is a field write shown at once.
    d.click(Role::Button, "Kitchen").unwrap();
    d.click(Role::Button, "Rename selected").unwrap();
    d.wait(Wait::Visible(Role::Button, "Garden".into()), 3).unwrap();
    assert!(d.c.w.store.out.iter().any(|r| matches!(r, Request::Mutate { record: 2, value: Value::Text(v), .. } if &**v == "Garden")));
    // O79 changed: the filter narrows the list.
    let f = d.find(Role::TextInput, "Filter vocabularies").unwrap();
    d.w().set_field_text(f, "loc");
    d.pump();
    d.wait(Wait::Value(Role::Label, "vocabularies count".into(), "1 entries".into()), 3).unwrap();
}

#[test]
fn concepts_show_as_a_tree_and_parent_links_refuse_cycles() {
    let (mut d, b) = common::setup();
    place(&mut d, &b);
    tab(&mut d, "Concepts and hierarchy");
    // O45 changed: indented by depth; "district" under both of its parents.
    d.wait(Wait::Visible(Role::Label, "Root concept · Linguas: Local".into()), 3).unwrap();
    d.wait(Wait::Visible(Role::Label, "  Is a place · Linguas: Local".into()), 3).unwrap();
    assert_eq!(d.c.access.as_ref().unwrap().find_all(Role::Button, "district").len(), 2, "under city and under zone");
    // O43: connecting place under district would make a cycle.
    d.click(Role::Button, "district").unwrap();
    d.click(Role::Button, "As parent").unwrap();
    d.click(Role::Button, "place").unwrap();
    d.click(Role::Button, "Connect parent").unwrap();
    d.wait(Wait::Value(Role::Label, "status".into(), ACYCLIC.into()), 3).unwrap();
    // O42: include in the chosen Lingua is a field write of `linguas`.
    d.click(Role::Button, "Vocabularies").unwrap();
    d.click(Role::Button, "Kitchen").unwrap();
    tab(&mut d, "Concepts and hierarchy");
    d.click(Role::Button, "zone").unwrap();
    d.click(Role::Button, "Include in Lingua").unwrap();
    assert!(d.c.w.store.out.iter().any(|r| matches!(r, Request::Mutate { record: 13, value: Value::Ids(v), .. } if v.contains(&2))));
    // O39: Create in the chosen Lingua.
    d.click(Role::TextInput, "Name (for create or rename)").unwrap();
    d.text("street");
    d.click(Role::Button, "Create").unwrap();
    assert!(matches!(&b.outbox().take().last().unwrap().1, Action::CreateConcept { lingua: 2, name } if &**name == "street"));
    // O41: delete leaves at once.
    d.click(Role::Button, "zone").unwrap();
    d.click(Role::Button, "Delete selected").unwrap();
    assert!(d.find(Role::Button, "zone").is_none());
    assert!(d.c.w.store.out.iter().any(|r| matches!(r, Request::Delete { record: 13, .. })));
}

#[test]
fn assertions_terms_definitions_and_history() {
    let (mut d, b) = common::setup();
    place(&mut d, &b);
    tab(&mut d, "Concepts and hierarchy");
    d.click(Role::Button, "city").unwrap();
    // O46–O49: a subject found by search; Assert with the chosen concept; Set identity.
    tab(&mut d, "Record assertions");
    d.click(Role::TextInput, "Subject Record").unwrap();
    d.text("milk");
    assert!(d.c.w.store.out.iter().any(|r| matches!(r, Request::Subscribe { sub, query, .. } if *sub == SUB + 6 && &**query == "complete records: milk")));
    snapshot(&mut d, SUB + 6, 1, vec![row(70, &[("head", t("Buy milk"))])]);
    d.pump();
    d.click(Role::Button, "Buy milk · #70").unwrap();
    d.click(Role::Button, "Assert").unwrap();
    d.click(Role::Button, "Set identity").unwrap();
    let sent = b.outbox().take();
    assert!(matches!(&sent[0].1, Action::Assert { record: 70, concept, target: None, .. } if &**concept == "city"));
    assert!(matches!(&sent[1].1, Action::SetIdentity { record: 70, concept: 11 }));
    // O55–O60: terms of the chosen concept.
    tab(&mut d, "Terms and translations");
    assert!(d.c.w.store.out.iter().any(|r| matches!(r, Request::Subscribe { query, .. } if &**query == "terms of concept 11")));
    snapshot(&mut d, SUB + 3, 1, vec![row(80, &[("name", t("cidade")), ("language", t("pt-br")), ("preferred", Value::Bool(true))])]);
    d.pump();
    d.wait(Wait::Visible(Role::Label, "pt-br · preferred".into()), 3).unwrap();
    d.click(Role::TextInput, "Term or original name").unwrap();
    d.text("ville");
    d.click(Role::TextInput, "Language tag (en, pt-BR, art-x-ithkuil; empty for all languages)").unwrap();
    d.text("fr");
    d.click(Role::Button, "Add alternative").unwrap();
    assert!(matches!(&b.outbox().take()[0].1, Action::AddTerm { concept: 11, name, language, preferred: false, personal: false } if &**name == "ville" && &**language == "fr"));
    d.click(Role::Button, "cidade").unwrap();
    d.click(Role::Button, "Remove selected term").unwrap();
    assert!(d.find(Role::Button, "cidade").is_none(), "removed at once");
    // O57: a definition version.
    d.click(Role::TextInput, "Definition (new Concept or new version)").unwrap();
    d.text("A large town.");
    d.click(Role::Button, "Save new definition version").unwrap();
    assert!(matches!(&b.outbox().take()[0].1, Action::ReviseDefinition { concept: 11, definition } if &**definition == "A large town."));
    // O65: a Record's history.
    tab(&mut d, "Record history");
    d.wait(Wait::Value(Role::Label, "history".into(), "Choose a Record and inspect its saved content versions.".into()), 3).unwrap();
    d.click(Role::TextInput, "Record").unwrap();
    d.text("milk");
    snapshot(&mut d, SUB + 6, 2, vec![row(70, &[("head", t("Buy milk"))])]);
    d.pump();
    d.click(Role::Button, "Buy milk · #70").unwrap();
    snapshot(&mut d, SUB + 5, 1, vec![row(90, &[("head", t("Buy milk")), ("body", t("2 litres")), ("amount", t("-1")), ("revision", Value::Int(2)), ("created_at", t("2026-11-24"))])]);
    d.pump();
    let h = d.find(Role::Label, "history").unwrap();
    assert!(d.c.w.text_of(h).unwrap().starts_with("1 saved content versions\nVersion 2 · 2026-11-24\nBuy milk"));
}
