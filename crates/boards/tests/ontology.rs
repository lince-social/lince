//! The ontology (O1–O83, Knowledge sources excepted) through the stage double and the protocol.

mod common;

use common::{row, snapshot};
use lince_boards::ontology::{ACYCLIC, OntologyDef, PERMANENT};
use lince_boards::outbox::Action;
use lince_boards::{Boards, Kind};
use lince_content::bus::{Request, Value};
use lince_content::harness::{StageDouble, Wait};
use lince_content::rows::Role;
use lince_content::vocab::Lod;
use std::sync::Arc;

const SUB: u32 = 120;

fn t(s: &str) -> Value {
    Value::Text(s.into())
}

fn ids(v: &[u64]) -> Value {
    Value::Ids(Arc::from(v.to_vec()))
}

fn place(d: &mut StageDouble, b: &Boards) {
    d.w().add_item(
        1,
        "Ontology",
        b.builder(Kind::Ontology(OntologyDef { sub: SUB })),
    );
    d.place(1, [0.0, 0.0], [900.0, 900.0], Lod::Live);
    d.pump();
    d.attach();
    snapshot(
        d,
        SUB,
        1,
        vec![
            row(
                1,
                &[
                    ("name", t("Local")),
                    ("visibility", t("private")),
                    ("permanent", Value::Bool(true)),
                    ("concept_count", Value::Int(2)),
                ],
            ),
            row(2, &[("name", t("Kitchen")), ("visibility", t("public"))]),
        ],
    );
    snapshot(
        d,
        SUB + 1,
        1,
        vec![
            row(10, &[("name", t("place")), ("linguas", ids(&[1]))]),
            row(
                11,
                &[
                    ("name", t("city")),
                    ("parents", ids(&[10])),
                    ("linguas", ids(&[1])),
                ],
            ),
            row(12, &[("name", t("district")), ("parents", ids(&[11, 13]))]),
            row(13, &[("name", t("zone"))]),
        ],
    );
    assert!(d.c.w.store.out.iter().any(|r| matches!(r, Request::Subscribe { sub, query, .. } if *sub == SUB + 6 && &**query == "record catalog")));
    snapshot(
        d,
        SUB + 6,
        1,
        vec![
            row(70, &[("head", t("Buy milk")), ("kind", t("task"))]),
            row(
                60,
                &[
                    ("head", t("Local Lince")),
                    ("kind", t("organ")),
                    ("permanent", Value::Bool(true)),
                ],
            ),
        ],
    );
    d.pump();
}

/// Opens the chooser `caption` and chooses `entry` in its menu by the keyboard (Down to it, then
/// Return).
fn choose(d: &mut StageDouble, caption: &str, entry: &str) {
    use lince_content::text::keys::keysym;
    d.click(Role::ComboBox, caption).unwrap();
    d.pump();
    for _ in 0..64 {
        d.press(keysym::DOWN);
        d.pump();
        let focused =
            d.c.w
                .focus
                .map(|f| f.1)
                .and_then(|n| d.c.w.rows.semantics.get(&n).and_then(|s| s.name.clone()));
        if focused.as_deref() == Some(entry) {
            d.press(keysym::RETURN);
            d.pump();
            return;
        }
    }
    panic!("no choice {entry:?} in {caption:?}");
}

/// Waits until a control or line exists in the tab (lists sit under its form, as the old: it may
/// lie below the scrolled view).
fn shown(d: &mut StageDouble, role: Role, name: &str) {
    for _ in 0..3 {
        if d.find(role, name).is_some() {
            return;
        }
        d.pump();
    }
    panic!("no {name:?}");
}

/// [`choose`] for a chooser further down the tab: scrolled to before it opens.
fn choose_far(d: &mut StageDouble, caption: &str, entry: &str) {
    use lince_content::text::keys::keysym;
    press(d, Role::ComboBox, caption);
    d.pump();
    for _ in 0..64 {
        d.press(keysym::DOWN);
        d.pump();
        let focused =
            d.c.w
                .focus
                .map(|f| f.1)
                .and_then(|n| d.c.w.rows.semantics.get(&n).and_then(|s| s.name.clone()));
        if focused.as_deref() == Some(entry) {
            d.press(keysym::RETURN);
            d.pump();
            return;
        }
    }
    panic!("no choice {entry:?} in {caption:?}");
}

fn tab(d: &mut StageDouble, name: &str) {
    d.click(Role::Button, name).unwrap();
}

#[test]
fn vocabularies_list_create_rename_and_refuse_the_permanent_one() {
    let (mut d, b) = common::setup();
    place(&mut d, &b);
    for n in [
        "Vocabularies",
        "Concepts and hierarchy",
        "Record assertions",
        "Terms and translations",
        "Record history",
    ] {
        d.wait(Wait::Visible(Role::Button, n.into()), 3).unwrap();
    }
    d.wait(Wait::Value(Role::Label, "status".into(), "Live".into()), 3)
        .unwrap();
    d.wait(Wait::Visible(Role::Button, "Local".into()), 3)
        .unwrap();
    d.wait(
        Wait::Visible(
            Role::Label,
            "private · 2 concepts · 0 Organs · permanent".into(),
        ),
        3,
    )
    .unwrap();
    d.click(Role::Button, "Local").unwrap();
    d.click(Role::Button, "Delete selected").unwrap();
    d.wait(
        Wait::Value(Role::Label, "status".into(), PERMANENT.into()),
        3,
    )
    .unwrap();
    d.click(Role::TextInput, "Name (for create or rename)")
        .unwrap();
    d.text("Garden");
    d.click(Role::Button, "Create").unwrap();
    d.wait(Wait::Visible(Role::Label, "Garden · saving".into()), 3)
        .unwrap();
    assert!(
        matches!(&b.outbox().take()[0].1, Action::CreateLingua { name, organ: Some(60) } if &**name == "Garden")
    );
    d.click(Role::Button, "Kitchen").unwrap();
    d.click(Role::Button, "Rename selected").unwrap();
    d.wait(Wait::Visible(Role::Button, "Garden".into()), 3)
        .unwrap();
    assert!(d.c.w.store.out.iter().any(|r| matches!(r, Request::Mutate { record: 2, value: Value::Text(v), .. } if &**v == "Garden")));
    d.wait(
        Wait::Value(
            Role::Label,
            "vocabularies count".into(),
            "2 entries · page 1".into(),
        ),
        3,
    )
    .unwrap();
    assert!(d.find(Role::TextInput, "Filter vocabularies").is_none());
    d.wait(Wait::Visible(Role::Label, "Local Lince".into()), 3)
        .unwrap();
    d.click(Role::ComboBox, "Organ (create or adopt into)")
        .unwrap();
    d.pump();
    assert!(
        d.find(Role::Button, "Buy milk").is_none(),
        "a task is not an Organ"
    );
}

#[test]
fn concepts_show_as_a_tree_and_parent_links_refuse_cycles() {
    let (mut d, b) = common::setup();
    place(&mut d, &b);
    tab(&mut d, "Concepts and hierarchy");
    d.wait(
        Wait::Visible(Role::Label, "Root concept · Linguas: Local".into()),
        3,
    )
    .unwrap();
    d.wait(
        Wait::Visible(Role::Label, "  Is a place · Linguas: Local".into()),
        3,
    )
    .unwrap();
    assert_eq!(
        d.c.access
            .as_ref()
            .unwrap()
            .find_all(Role::Button, "district")
            .len(),
        2,
        "under city and under zone"
    );
    d.click(Role::Button, "place").unwrap();
    choose(
        &mut d,
        "Parent concept (selected concept is a…)",
        "district",
    );
    d.click(Role::Button, "Connect parent").unwrap();
    d.wait(Wait::Value(Role::Label, "status".into(), ACYCLIC.into()), 3)
        .unwrap();
    d.click(Role::Button, "Vocabularies").unwrap();
    d.click(Role::Button, "Kitchen").unwrap();
    tab(&mut d, "Concepts and hierarchy");
    d.click(Role::Button, "zone").unwrap();
    d.click(Role::Button, "Include in Lingua").unwrap();
    assert!(d.c.w.store.out.iter().any(
        |r| matches!(r, Request::Mutate { record: 13, value: Value::Ids(v), .. } if v.contains(&2))
    ));
    d.click(Role::TextInput, "Name (for create or rename)")
        .unwrap();
    d.text("street");
    d.click(Role::Button, "Create").unwrap();
    assert!(
        matches!(&b.outbox().take().last().unwrap().1, Action::CreateConcept { lingua: 2, name } if &**name == "street")
    );
    d.click(Role::Button, "zone").unwrap();
    d.click(Role::Button, "Delete selected").unwrap();
    assert!(d.find(Role::Button, "zone").is_none());
    assert!(
        d.c.w
            .store
            .out
            .iter()
            .any(|r| matches!(r, Request::Delete { record: 13, .. }))
    );
}

#[test]
fn assertions_terms_definitions_and_history() {
    let (mut d, b) = common::setup();
    place(&mut d, &b);
    tab(&mut d, "Concepts and hierarchy");
    d.click(Role::Button, "city").unwrap();
    tab(&mut d, "Record assertions");
    d.wait(Wait::Visible(Role::Label, "No object — tag".into()), 3)
        .unwrap();
    choose(&mut d, "Subject Record", "Buy milk");
    d.click(Role::Button, "Assert").unwrap();
    d.click(Role::Button, "Set identity").unwrap();
    let sent = b.outbox().take();
    assert!(
        matches!(&sent[0].1, Action::Assert { record: 70, concept, target: None, .. } if &**concept == "city")
    );
    assert!(matches!(
        &sent[1].1,
        Action::SetIdentity {
            record: 70,
            concept: 11
        }
    ));
    tab(&mut d, "Terms and translations");
    assert!(d.c.w.store.out.iter().any(
        |r| matches!(r, Request::Subscribe { query, .. } if &**query == "terms of concept 11")
    ));
    snapshot(
        &mut d,
        SUB + 3,
        1,
        vec![row(
            80,
            &[
                ("name", t("cidade")),
                ("language", t("pt-br")),
                ("preferred", Value::Bool(true)),
            ],
        )],
    );
    d.pump();
    assert!(d.find(Role::Label, "pt-br · preferred").is_some());
    press(&mut d, Role::TextInput, "Term or original name");
    d.text("ville");
    press(
        &mut d,
        Role::TextInput,
        "Language tag (en, pt-BR, art-x-ithkuil; empty for all languages)",
    );
    d.text("fr");
    press(&mut d, Role::Button, "Add alternative");
    assert!(
        matches!(&b.outbox().take()[0].1, Action::AddTerm { concept: 11, name, language, preferred: false, personal: false } if &**name == "ville" && &**language == "fr")
    );
    press(&mut d, Role::Button, "cidade");
    press(&mut d, Role::Button, "Remove selected term");
    assert!(d.find(Role::Button, "cidade").is_none(), "removed at once");
    press(
        &mut d,
        Role::TextInput,
        "Definition (new Concept or new version)",
    );
    d.text("A large town.");
    press(&mut d, Role::Button, "Save new definition version");
    assert!(
        matches!(&b.outbox().take()[0].1, Action::ReviseDefinition { concept: 11, definition } if &**definition == "A large town.")
    );
    tab(&mut d, "Record history");
    d.wait(
        Wait::Value(
            Role::Label,
            "history".into(),
            "Choose a Record and inspect its saved content versions.".into(),
        ),
        3,
    )
    .unwrap();
    choose(&mut d, "Record", "Buy milk");
    d.click(Role::Button, "Inspect content history").unwrap();
    assert!(d.c.w.store.out.iter().any(|r| matches!(r, Request::Subscribe { sub, query, .. } if *sub == SUB + 5 && &**query == "history of record 70")));
    snapshot(
        &mut d,
        SUB + 5,
        1,
        vec![row(
            90,
            &[
                ("head", t("Buy milk")),
                ("body", t("2 litres")),
                ("amount", t("-1")),
                ("revision", Value::Int(2)),
                ("created_at", t("2026-11-24")),
            ],
        )],
    );
    d.pump();
    let h = d.find(Role::Label, "history").unwrap();
    assert!(
        d.c.w
            .text_of(h)
            .unwrap()
            .starts_with("1 saved content versions\nVersion 2 · 2026-11-24\nBuy milk")
    );
}

/// The subscription the boards opened for `query`.
fn sub_of(d: &StageDouble, query: &str) -> Option<u32> {
    d.c.w.store.out.iter().rev().find_map(|r| match r {
        Request::Subscribe { sub, query: q, .. } if &**q == query => Some(*sub),
        _ => None,
    })
}

fn last(b: &Boards) -> Action {
    b.outbox()
        .pending()
        .last()
        .map(|x| x.1.clone())
        .expect("an action")
}

/// Clicks a control, scrolling the ontology's body until it can be pressed.
fn press(d: &mut StageDouble, role: Role, name: &str) {
    for dy in [0.0, 120.0, 120.0, 120.0, 120.0, 120.0, 120.0, -2000.0] {
        if dy != 0.0 {
            let n = d.find(Role::Label, "status").unwrap();
            let r = d.node_rect(n).unwrap();
            d.wheel([r[0] + 20.0, r[1] + 60.0], dy);
            d.pump();
        }
        if d.click(role, name).is_ok() {
            return;
        }
    }
    d.click(role, name).unwrap();
}

#[test]
fn publishing_packages_wording_and_features_send_actions_and_inspect_by_queries() {
    let (mut d, b) = common::setup();
    place(&mut d, &b);
    d.click(Role::Button, "Kitchen").unwrap();
    let pubs = sub_of(&d, "publications of lingua 2").expect("its publications");
    snapshot(
        &mut d,
        pubs,
        1,
        vec![
            row(
                31,
                &[("revision", Value::Int(2)), ("visibility", t("active"))],
            ),
            row(
                30,
                &[("revision", Value::Int(1)), ("visibility", t("withdrawn"))],
            ),
        ],
    );
    d.pump();
    d.wait(
        Wait::Visible(Role::Button, "Inspect publication 2".into()),
        3,
    )
    .unwrap();
    d.wait(
        Wait::Visible(Role::Button, "Inspect publication 1 · withdrawn".into()),
        3,
    )
    .unwrap();
    d.click(Role::Button, "Publish selected").unwrap();
    assert_eq!(last(&b), Action::Publish { lingua: 2 });
    d.click(Role::Button, "Withdraw publication").unwrap();
    assert_eq!(last(&b), Action::Withdraw { publication: 31 });
    press(&mut d, Role::Button, "Inspect publication 2");
    let insp = sub_of(&d, r#"inspect {"publication":31}"#).expect("an inspection query");
    snapshot(
        &mut d,
        insp,
        1,
        vec![
            row(
                900,
                &[
                    ("kind", t("publication")),
                    ("name", t("Kitchen")),
                    ("revision", Value::Int(2)),
                    ("concept_count", Value::Int(4)),
                    ("source", t("o_1")),
                ],
            ),
            row(
                901,
                &[
                    ("kind", t("meaning")),
                    ("original_name", t("braise")),
                    ("definition", t("To cook slowly.")),
                ],
            ),
        ],
    );
    d.pump();
    d.wait(
        Wait::Visible(
            Role::Label,
            "Publication: Kitchen · revision 2 · 4 Concepts\nSource Organ: o_1".into(),
        ),
        3,
    )
    .unwrap();
    d.wait(
        Wait::Visible(Role::Label, "braise: To cook slowly.".into()),
        3,
    )
    .unwrap();
    press(&mut d, Role::Button, "Export shared translations");
    let export = sub_of(&d, r#"inspect {"export":2}"#).expect("the export query");
    snapshot(
        &mut d,
        export,
        1,
        vec![row(
            902,
            &[("kind", t("package")), ("body", t(r#"{"translations":1}"#))],
        )],
    );
    d.pump();
    let f = d
        .find(
            Role::TextInput,
            "Published package (copy to share or paste to inspect)",
        )
        .unwrap();
    assert_eq!(d.c.w.field_text(f), Some(r#"{"translations":1}"#));
    press(&mut d, Role::Button, "Adopt pasted package");
    assert_eq!(
        last(&b),
        Action::AdoptPackage {
            package: r#"{"translations":1}"#.into(),
            organ: Some(60)
        }
    );
    press(&mut d, Role::Button, "Local");
    press(&mut d, Role::Button, "Publish selected");
    d.wait(
        Wait::Value(
            Role::Label,
            "status".into(),
            lince_boards::ontology::more_reserved().into(),
        ),
        3,
    )
    .unwrap();
    tab(&mut d, "Concepts and hierarchy");
    d.click(Role::Button, "city").unwrap();
    tab(&mut d, "Terms and translations");
    press(
        &mut d,
        Role::TextInput,
        "Language tag (en, pt-BR, art-x-ithkuil; empty for all languages)",
    );
    d.text("pt-BR");
    press(&mut d, Role::Button, "Use this vocabulary language");
    assert_eq!(
        last(&b),
        Action::SetLanguage {
            language: "pt-br".into()
        }
    );
    let f = d.find(Role::TextInput, "Terminology context").unwrap();
    assert_eq!(d.c.w.field_text(f), Some("General"));
    d.w().set_field_text(f, "Kitchen");
    d.pump();
    press(&mut d, Role::Button, "Use context");
    assert_eq!(
        last(&b),
        Action::SetContext {
            context: "Kitchen".into()
        }
    );
    press(&mut d, Role::Button, "Restore original wording");
    assert_eq!(last(&b), Action::RestoreOriginal { concept: 11 });
    press(&mut d, Role::Button, "thread");
    assert!(sub_of(&d, r#"inspect {"feature":"thread"}"#).is_some());
    press(&mut d, Role::Button, "Preview accepting this meaning");
    let prev = sub_of(&d, r#"inspect {"feature_preview":{"feature":"thread","concept":11,"enabled":true,"write":false}}"#).expect("the preview query");
    snapshot(
        &mut d,
        prev,
        1,
        vec![row(
            903,
            &[
                ("kind", t("preview")),
                ("amount", Value::Int(3)),
                ("concept_count", Value::Int(0)),
                ("permanent", Value::Bool(true)),
            ],
        )],
    );
    d.pump();
    d.wait(
        Wait::Visible(
            Role::Label,
            "Reviewed change: 3 existing Assertions · 0 incompatible · can apply".into(),
        ),
        3,
    )
    .unwrap();
    press(&mut d, Role::Button, "Apply reviewed feature change");
    assert_eq!(
        last(&b),
        Action::BindFeature {
            feature: "thread".into(),
            concept: 11,
            enabled: true,
            write: false
        }
    );
}

#[test]
fn knowledge_sources_search_local_records_and_sources_and_keep_a_reference() {
    let (mut d, b) = common::setup();
    place(&mut d, &b);
    tab(&mut d, "Knowledge sources");
    d.click(
        Role::TextInput,
        "Search local Records and selected knowledge sources",
    )
    .unwrap();
    d.text("Adams");
    let local = sub_of(&d, "records with head: Adams").expect("a local search");
    snapshot(
        &mut d,
        local,
        1,
        vec![row(70, &[("head", t("Douglas Adams"))])],
    );
    d.pump();
    shown(&mut d, Role::Label, "Douglas Adams · 70");
    press(&mut d, Role::Button, "List sources");
    let srcs = sub_of(&d, "knowledge sources").expect("the sources");
    snapshot(
        &mut d,
        srcs,
        1,
        vec![
            row(
                80,
                &[
                    ("name", t("Example knowledge collection")),
                    ("kind", t("online")),
                ],
            ),
            row(81, &[("name", t("Wikidata (en)")), ("kind", t("online"))]),
        ],
    );
    d.pump();
    shown(
        &mut d,
        Role::Button,
        "Example knowledge collection · online source · selected",
    );
    press(&mut d, Role::Button, "Wikidata (en) · online source");
    shown(
        &mut d,
        Role::Button,
        "Wikidata (en) · online source · selected",
    );
    press(&mut d, Role::Button, "Search selected sources");
    let q = r#"knowledge search {"text":"Adams","sources":["Example knowledge collection","Wikidata (en)"]}"#;
    let search = sub_of(&d, q).expect("a source search");
    snapshot(
        &mut d,
        search,
        1,
        vec![
            row(
                90,
                &[
                    ("kind", t("source")),
                    ("name", t("Wikidata (en)")),
                    ("permanent", Value::Bool(false)),
                ],
            ),
            row(
                91,
                &[
                    ("kind", t("result")),
                    ("name", t("Douglas Adams")),
                    ("source", t("Wikidata (en)")),
                    ("concept_id", t("Q42")),
                ],
            ),
        ],
    );
    d.pump();
    shown(
        &mut d,
        Role::Label,
        "Wikidata (en) · more results available",
    );
    press(&mut d, Role::Button, "Douglas Adams");
    let item = sub_of(
        &d,
        r#"inspect {"knowledge_item":{"source":"Wikidata (en)","item":"Q42"}}"#,
    )
    .expect("the item's query");
    snapshot(
        &mut d,
        item,
        1,
        vec![row(
            92,
            &[
                ("kind", t("item")),
                ("name", t("Douglas Adams (Q42)")),
                ("source", t("Wikidata (en)")),
                ("revision", Value::Int(7)),
                ("visibility", t("cached")),
                ("body", t("English writer")),
                ("message", t("CC0")),
            ],
        )],
    );
    d.pump();
    shown(&mut d, Role::Label, "Douglas Adams (Q42)");
    shown(&mut d, Role::Label, "License: CC0");
    press(&mut d, Role::Button, "Keep a reference Record");
    assert_eq!(
        last(&b),
        Action::KeepReference {
            source: "Wikidata (en)".into(),
            item: "Q42".into(),
            organ: Some(60)
        }
    );
}

#[test]
fn the_knowledge_tab_is_the_old_form_with_its_choosers() {
    let (mut d, b) = common::setup();
    place(&mut d, &b);
    tab(&mut d, "Knowledge sources");
    d.pump();
    let top = |d: &StageDouble, role: Role, name: &str| {
        d.find(role, name)
            .and_then(|n| d.node_rect(n))
            .map(|r| r[1])
            .unwrap_or_else(|| panic!("no {name:?}"))
    };
    let order = [
        (
            Role::TextInput,
            "Search local Records and selected knowledge sources",
        ),
        (Role::Button, "Clear my temporary content"),
        (
            Role::TextInput,
            "Archive, dump selection, or portable knowledge package",
        ),
        (Role::Button, "Add offline source"),
        (Role::TextInput, "Dump language (en, pt, ar, …)"),
        (Role::Button, "Import portable knowledge"),
        (
            Role::TextInput,
            "Optional related item and asset IDs to save (comma separated)",
        ),
        (
            Role::ComboBox,
            "Local Concept for an explicit source meaning mapping",
        ),
        (
            Role::TextInput,
            "External meaning identifier (from the source item)",
        ),
        (Role::Button, "Map as a unit"),
        (
            Role::ComboBox,
            "Organ for kept references and saved knowledge",
        ),
        (Role::ComboBox, "Saved knowledge or reference Record"),
        (Role::Button, "Review latest source changes"),
        (Role::Button, "Create a separate local copy"),
    ];
    let tops: Vec<f32> = order
        .iter()
        .map(|(role, name)| top(&d, *role, name))
        .collect();
    assert!(
        tops.windows(2).all(|p| p[0] < p[1]),
        "the old order: {tops:?}"
    );
    let package = d
        .find(
            Role::TextInput,
            "Archive, dump selection, or portable knowledge package",
        )
        .unwrap();
    assert!(d.node_rect(package).unwrap()[3] < 40.0, "one line");
    choose_far(&mut d, "Saved knowledge or reference Record", "Buy milk");
    press(&mut d, Role::Button, "Export knowledge with dependencies");
    assert!(
        sub_of(
            &d,
            r#"inspect {"knowledge":"{\"export\":{\"record\":70}}"}"#
        )
        .is_some(),
        "the export names the chosen Record"
    );
    choose_far(
        &mut d,
        "Local Concept for an explicit source meaning mapping",
        "city",
    );
    press(&mut d, Role::Button, "Map as a predicate");
    d.wait(
        Wait::Value(
            Role::Label,
            "status".into(),
            "Read the source item before mapping a meaning".into(),
        ),
        3,
    )
    .unwrap();
}

/// "Open local knowledge file", as the old: a file chosen in the interface's picker (a grant, no
/// path) is read; the package field shows "Loaded <name> (N bytes)" and the package buttons send
/// the file's text while it does; a closed picker changes nothing, a file that is not text is
/// said in the status, one pick at a time.
#[test]
fn open_local_knowledge_file_reads_the_picked_file_into_the_package() {
    use lince_content::bus::{Body, Envelope};
    use lince_content::vocab::{FileGrant, FileMode, FileScope};
    use lince_content::world::ShellEvent;
    let (mut d, b) = common::setup();
    let opened = std::rc::Rc::new(std::cell::Cell::new(0));
    let o = opened.clone();
    d.w().set_file_picker(std::rc::Rc::new(move |_, ask| {
        assert!(
            ask.mode == FileMode::Read && ask.scope == FileScope::File,
            "one file, read only"
        );
        o.set(o.get() + 1);
        Some(76 + o.get())
    }));
    place(&mut d, &b);
    tab(&mut d, "Knowledge sources");
    d.pump();
    let top = |d: &StageDouble, role: Role, name: &str| {
        d.node_rect(d.find(role, name).unwrap()).unwrap()[1]
    };
    let open = top(&d, Role::Button, "Open local knowledge file");
    assert!(
        top(
            &d,
            Role::TextInput,
            "Archive, dump selection, or portable knowledge package"
        ) < open
            && open < top(&d, Role::Button, "Add offline source")
    );
    press(&mut d, Role::Button, "Open local knowledge file");
    assert_eq!(opened.get(), 1);
    d.w().shell_event(&ShellEvent::FileRefused {
        item: 1,
        reason: lince_content::files::CANCELLED.into(),
    });
    d.pump();
    let package = d
        .find(
            Role::TextInput,
            "Archive, dump selection, or portable knowledge package",
        )
        .unwrap();
    assert_eq!(d.c.w.field_text(package), Some(""));
    press(&mut d, Role::Button, "Open local knowledge file");
    press(&mut d, Role::Button, "Open local knowledge file");
    assert_eq!(opened.get(), 2, "one pick at a time");
    d.w().shell_event(&ShellEvent::FileGranted {
        item: 1,
        grants: vec![FileGrant {
            source: "file:00ff".into(),
            name: "dump.json".into(),
            mode: FileMode::Read,
            scope: FileScope::File,
        }],
    });
    d.pump();
    let id = d.c.w.store.out.iter().find_map(|r| match r {
        Request::Fetch {
            id,
            source,
            max_bytes,
        } if &**source == "file:00ff" => Some((*id, *max_bytes)),
        _ => None,
    });
    let (id, max) = id.expect("the granted file is read");
    assert_eq!(max, 4 * 1024 * 1024);
    let text = r#"{"entities":{"Q42":{}}}"#;
    d.c.bus.push_back(Envelope {
        stamp: 2,
        body: Body::Fetched {
            id,
            result: Ok(Arc::from(text.as_bytes())),
        },
    });
    d.pump();
    d.wait(
        Wait::Value(
            Role::Label,
            "status".into(),
            "Knowledge file ready to inspect or import".into(),
        ),
        3,
    )
    .unwrap();
    let label = format!("Loaded dump.json ({} bytes)", text.len());
    assert_eq!(d.c.w.field_text(package), Some(label.as_str()));
    press(&mut d, Role::Button, "Import Wikidata JSON selection");
    let Action::Knowledge { change } = last(&b) else {
        panic!("a knowledge change")
    };
    let sent: serde_json::Value = serde_json::from_str(&change).unwrap();
    assert_eq!(sent["import_dump"]["text"], text);
    d.w().set_field_text(package, "pasted");
    d.pump();
    press(&mut d, Role::Button, "Add offline source");
    let Action::Knowledge { change } = last(&b) else {
        panic!("a knowledge change")
    };
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&change).unwrap()["install_archive"]["package"],
        "pasted"
    );
    press(&mut d, Role::Button, "Open local knowledge file");
    d.w().shell_event(&ShellEvent::FileGranted {
        item: 1,
        grants: vec![FileGrant {
            source: "file:0100".into(),
            name: "photo.png".into(),
            mode: FileMode::Read,
            scope: FileScope::File,
        }],
    });
    d.pump();
    let id = d.c.w.store.out.iter().rev().find_map(|r| match r {
        Request::Fetch { id, source, .. } if &**source == "file:0100" => Some(*id),
        _ => None,
    });
    d.c.bus.push_back(Envelope {
        stamp: 3,
        body: Body::Fetched {
            id: id.unwrap(),
            result: Ok(Arc::from(&[0xffu8, 0xfe][..])),
        },
    });
    d.pump();
    d.wait(
        Wait::Value(
            Role::Label,
            "status".into(),
            "stream did not contain valid UTF-8".into(),
        ),
        3,
    )
    .unwrap();
    assert_eq!(d.c.w.field_text(package), Some("pasted"));
}
