use lince_components::editor::{self, DocStore, Syntax};
use lince_content::bus::{Body, Envelope, FieldCatalogue, Patch, Receipt, Reply, Request, Value};
use lince_content::harness::{StageDouble, headless_content};
use lince_content::rows::Role;
use lince_content::style::LayoutStyle;
use lince_content::text::face_from_bytes;
use lince_content::vocab::Lod;
use lince_controls::look;
use lince_files::runs::{CommandLanguage, CommandSettings};
use lince_ide::runs::{IdeRun, LinguaReport};
use std::rc::Rc;
use std::sync::Arc;

fn show() -> (StageDouble, Rc<DocStore>) {
    let bytes = include_bytes!("../../../institute/assets/fonts/DejaVuSans/DejaVuSansMono.ttf");
    let mut fonts = lince_content::text::FontDb::default();
    fonts.push(face_from_bytes(Arc::new(bytes.to_vec()), 0).unwrap());
    let (content, block) = headless_content(Arc::new(fonts)).unwrap();
    let mut d = StageDouble::new(content, block, [1500.0, 960.0]);
    d.w().schema = FieldCatalogue::new(&[("body", 2)]);
    d.w().store_patch(&Patch {
        record: 5,
        field: 2,
        rev: 1,
        value: Value::Text("print(1);".into()),
    });
    let docs = Rc::new(DocStore::default());
    let registered = docs.clone();
    d.w().add_item(
        1,
        "Command",
        Rc::new(move |w, _, parent| {
            let host = look::column(w, parent, 4.0);
            lince_ide::command::tools(
                w,
                host,
                5,
                &registered,
                290.0,
                Rc::new(|w, parent| {
                    look::value_label(
                        w,
                        parent,
                        LayoutStyle::default(),
                        14.0,
                        look::INK,
                        "Raw body",
                        |w| w.cell(5, 2).display(),
                    );
                }),
            );
        }),
    );
    d.place(1, [0.0, 0.0], [950.0, 720.0], Lod::Live);
    d.pump();
    d.attach();
    (d, docs)
}

fn request_id(d: &StageDouble, part: &str) -> u64 {
    d.c.w
        .store
        .out
        .iter()
        .rev()
        .find_map(|request| match request {
            Request::Run { id, spec, .. } if spec.contains(part) => Some(*id),
            _ => None,
        })
        .expect("requested a language tool")
}

fn answer(d: &mut StageDouble, part: &str, result: Reply) {
    reply(d, request_id(d, part), result);
}

fn reply(d: &mut StageDouble, id: u64, result: Reply) {
    d.c.bus.push_back(Envelope {
        stamp: id,
        body: Body::Receipt(Receipt::Done {
            id,
            result: Ok(Some(result)),
        }),
    });
    d.pump();
    d.pump();
}

#[test]
fn changing_language_and_switching_editors_keeps_edits_and_refuses_old_format_results() {
    let (mut d, docs) = show();
    let settings = |language| {
        Reply::new(CommandSettings {
            language,
            managed: false,
        })
    };
    answer(&mut d, "command-language", settings(CommandLanguage::Bash));
    assert!(d.find(Role::Label, "Raw body").is_some());
    d.click(Role::Button, "Lingua").unwrap();
    answer(&mut d, "Lingua", settings(CommandLanguage::Lingua));
    d.click(Role::Button, "Code editor").unwrap();
    d.pump();
    let doc = docs.body(d.w(), 5, 2, Syntax::Lingua);
    assert!(doc.borrow().view_node(1).is_some());
    d.click(Role::Button, "Format").unwrap();
    editor::replace(d.w(), &doc, 1, 6..7, "2");
    answer(
        &mut d,
        "lingua",
        Reply::new(LinguaReport {
            issue: None,
            formatted: Some("print(1);\n".into()),
        }),
    );
    assert_eq!(doc.borrow().text(), "print(2);");
    d.click(Role::Button, "Plain editor").unwrap();
    d.pump();
    assert!(d.find(Role::Label, "Raw body").is_some());
    assert_eq!(&*d.w().store.peek(5, 2).display(), "print(2);");
    assert_eq!(lince_ide::language_of("example.lingua"), Some("lingua"));
    let run = IdeRun::Lingua {
        text: "print(2);".into(),
        format: true,
        file: false,
    };
    assert_eq!(IdeRun::parse(&run.spec()), Some(Ok(run)));
}

#[test]
fn synced_script_can_be_completed_checked_and_formatted_without_changing_language() {
    let (mut d, docs) = show();
    answer(
        &mut d,
        "command-language",
        Reply::new(CommandSettings {
            language: CommandLanguage::Lingua,
            managed: true,
        }),
    );
    assert!(d.find(Role::Button, "Bash").is_none());
    d.click(Role::Button, "Code editor").unwrap();
    d.pump();
    let doc = docs.body(d.w(), 5, 2, Syntax::Lingua);
    editor::replace(d.w(), &doc, 1, 0..5, "pri");
    d.pump();
    d.click(Role::Button, "Complete").unwrap();
    d.click(Role::Button, "print").unwrap();
    assert_eq!(doc.borrow().text(), "print(1);");
    d.click(Role::Button, "Check").unwrap();
    answer(
        &mut d,
        "lingua",
        Reply::new(LinguaReport {
            issue: Some((0, "Example diagnostic".into())),
            formatted: None,
        }),
    );
    assert_eq!(doc.borrow().marks().len(), 1);
    assert_eq!(&*d.w().store.peek(5, 2).display(), "print(1);");
    d.click(Role::Button, "Format").unwrap();
    answer(
        &mut d,
        "lingua",
        Reply::new(LinguaReport {
            issue: None,
            formatted: Some("print(1);\n".into()),
        }),
    );
    assert!(doc.borrow().marks().is_empty());
    assert_eq!(&*d.w().store.peek(5, 2).display(), "print(1);\n");
    let feedback = d.find(Role::Label, "Language feedback").unwrap();
    assert_eq!(
        d.c.w.text_of(feedback).as_deref(),
        Some("Formatted · Undo restores the previous text")
    );
    editor::undo(d.w(), &doc, 1, false);
    d.pump();
    assert_eq!(doc.borrow().text(), "print(1);");
    assert_eq!(d.c.w.text_of(feedback).as_deref(), Some(""));
}

fn active() -> (StageDouble, Rc<std::cell::RefCell<editor::Doc>>) {
    let (mut d, docs) = show();
    answer(
        &mut d,
        "command-language",
        Reply::new(CommandSettings {
            language: CommandLanguage::Lingua,
            managed: true,
        }),
    );
    d.click(Role::Button, "Code editor").unwrap();
    d.pump();
    let doc = docs.body(d.w(), 5, 2, Syntax::Lingua);
    let view = doc.borrow().view_node(1).unwrap();
    d.w().set_focus(Some(view));
    (d, doc)
}

fn pause(d: &mut StageDouble) {
    d.pump();
    let later = d.w().now_ns + 400_000_000;
    d.w().run_timers(later);
    d.pump();
}

#[test]
fn typing_completes_names_and_a_late_reply_never_replaces_new_text() {
    use lince_ide::runs::LinguaMatch;
    let (mut d, doc) = active();
    editor::replace(d.w(), &doc, 1, 0..9, "let count = 4;\nprint(cou");
    pause(&mut d);
    d.click(Role::Button, "count").unwrap();
    assert_eq!(doc.borrow().text(), "let count = 4;\nprint(count");
    let len = doc.borrow().rope.len_chars();
    editor::replace(d.w(), &doc, 1, 0..len, "print(\"🍏\", @ap");
    pause(&mut d);
    let names = || {
        Reply::new(vec![LinguaMatch {
            label: "@apples · Fruit".into(),
            token: "@apples".into(),
        }])
    };
    answer(&mut d, "lingua-lookup", names());
    d.click(Role::Button, "@apples · Fruit").unwrap();
    assert_eq!(&*d.w().store.peek(5, 2).display(), "print(\"🍏\", @apples");
    let len = doc.borrow().rope.len_chars();
    editor::replace(d.w(), &doc, 1, 0..len, "records(#fr");
    pause(&mut d);
    answer(
        &mut d,
        "\"token\":\"#fr\"",
        Reply::new(vec![LinguaMatch {
            label: "#fruit".into(),
            token: "#fruit".into(),
        }]),
    );
    d.click(Role::Button, "#fruit").unwrap();
    assert_eq!(doc.borrow().text(), "records(#fruit");
    editor::replace(d.w(), &doc, 1, 0..14, "@ap");
    pause(&mut d);
    editor::replace(d.w(), &doc, 1, 0..3, "print(3);");
    answer(&mut d, "lingua-lookup", names());
    assert!(d.find(Role::Button, "@apples · Fruit").is_none());
    assert_eq!(doc.borrow().text(), "print(3);");
}

#[test]
fn live_check_marks_the_line_explains_it_and_clears_the_old_hint() {
    let (mut d, doc) = active();
    let view = doc.borrow().view_node(1).unwrap();
    editor::replace(d.w(), &doc, 1, 0..9, "print(7);\nprint(;");
    pause(&mut d);
    let issue = || {
        Reply::new(LinguaReport {
            issue: Some((1, "Expected expression".into())),
            formatted: None,
        })
    };
    answer(&mut d, "\"format\":false", issue());
    let row = d.c.w.lists[&view].rows[&1].root;
    assert_eq!(
        d.c.w.rows.handlers[&row].tooltip.as_deref(),
        Some("Expected expression")
    );
    editor::replace(d.w(), &doc, 1, 6..7, "8");
    d.pump();
    assert!(doc.borrow().marks().is_empty());
    assert!(d.c.w.rows.handlers[&row].tooltip.is_none());
    pause(&mut d);
    d.click(Role::Button, "Plain editor").unwrap();
    answer(&mut d, "\"format\":false", issue());
    assert!(doc.borrow().marks().is_empty());
    assert_eq!(&*d.w().store.peek(5, 2).display(), "print(8);\nprint(;");
}

#[test]
fn ctrl_click_opens_the_resolved_record_but_plain_click_edits() {
    use lince_content::reactive::RtExt;
    use lince_content::vocab::Mods;
    for (open, gutter) in [active, active_file].into_iter().zip([44.0, 64.0]) {
        let (mut d, doc) = open();
        let view = doc.borrow().view_node(1).unwrap();
        let event = d.w().rt.event_name("open-record-uid");
        let opened = Rc::new(std::cell::RefCell::new(Vec::new()));
        let heard = opened.clone();
        let root = d.w().rt.root();
        d.w().within(root, |w| {
            w.listen(event, move |_, msg| {
                heard
                    .borrow_mut()
                    .push(msg.payload.downcast_ref::<Arc<str>>().unwrap().to_string());
            });
        });
        let len = doc.borrow().rope.len_chars();
        editor::replace(d.w(), &doc, 1, 0..len, "print(@fresh-fruit);");
        d.pump();
        let row = d.c.w.lists[&view].rows[&0].root;
        assert_eq!(
            d.c.w.rows.handlers[&row].tooltip.as_deref(),
            Some("Ctrl+click an @reference to open its Record")
        );
        let press = d.c.w.rows.handlers[&row].press.clone().unwrap();
        let x = gutter + d.c.w.text.cell_width(0, 14.0) * 9.2;
        press(d.w(), row, [x, 8.0], 1, Mods(0));
        assert_eq!(doc.borrow().caret(1).unwrap().at, 9);
        assert!(
            !d.c.w
                .store
                .out
                .iter()
                .any(|r| matches!(r, Request::Run {spec, ..} if spec.contains("lingua-lookup")))
        );
        press(d.w(), row, [x, 8.0], 1, Mods(Mods::CTRL));
        answer(
            &mut d,
            "\"open\":true",
            Reply::new(Arc::<str>::from("r_EXAMPLE")),
        );
        assert_eq!(*opened.borrow(), ["r_EXAMPLE"]);
        assert_eq!(doc.borrow().text(), "print(@fresh-fruit);");
    }
}

fn active_file() -> (StageDouble, Rc<std::cell::RefCell<editor::Doc>>) {
    use lince_ide::{Ide, IdeDef, Tab};
    let bytes = include_bytes!("../../../institute/assets/fonts/DejaVuSans/DejaVuSansMono.ttf");
    let mut fonts = lince_content::text::FontDb::default();
    fonts.push(face_from_bytes(Arc::new(bytes.to_vec()), 0).unwrap());
    let (content, block) = headless_content(Arc::new(fonts)).unwrap();
    let mut d = StageDouble::new(content, block, [1500.0, 960.0]);
    let docs = Rc::new(DocStore::default());
    let file: Arc<str> = "file:0123456789abcdef0123456789abcdef/file.lingua".into();
    let doc = docs.open(&editor::EditorDef {
        doc: file.clone(),
        text: "".into(),
        syntax: Syntax::Lingua,
        tab: 4,
        face: 0,
        size: 14.0,
    });
    let ide = Ide::install(d.w(), docs);
    d.w().add_item(
        1,
        "IDE Castle",
        ide.builder(IdeDef {
            tabs: vec![Tab {
                source: file.clone(),
                name: "file.lingua".into(),
            }],
            active: Some(file),
            ..IdeDef::default()
        }),
    );
    d.place(1, [0.0, 0.0], [1120.0, 800.0], Lod::Live);
    d.pump();
    d.attach();
    let view = doc.borrow().view_node(1).unwrap();
    d.w().set_focus(Some(view));
    (d, doc)
}

#[test]
fn ide_files_use_the_same_local_completion_and_check_the_outer_file() {
    let (mut d, doc) = active_file();
    editor::replace(d.w(), &doc, 1, 0..0, "let apples = 4;\nprint(app");
    pause(&mut d);
    answer(
        &mut d,
        "\"file\":true",
        Reply::new(LinguaReport {
            issue: Some((1, "Missing closing parenthesis".into())),
            formatted: None,
        }),
    );
    assert_eq!(doc.borrow().marks()[0].0, 1);
    d.click(Role::Button, "apples").unwrap();
    assert_eq!(doc.borrow().text(), "let apples = 4;\nprint(apples");
    editor::undo(d.w(), &doc, 1, false);
    assert_eq!(doc.borrow().text(), "let apples = 4;\nprint(app");
}

#[test]
fn keyboard_completion_can_dismiss_and_moving_the_caret_prevents_stale_edits() {
    use lince_content::text::keys::keysym;
    use lince_content::vocab::Mods;
    let (mut d, doc) = active();
    d.press_key(keysym::LOWER_A, Mods(Mods::CTRL));
    d.type_keys("pri");
    d.pump();
    assert_eq!(doc.borrow().text(), "pri");
    d.press_key(0x20, Mods(Mods::CTRL));
    assert!(d.find(Role::Button, "print").is_some());
    d.press_key(keysym::ESCAPE, Mods(0));
    pause(&mut d);
    assert!(d.find(Role::Button, "print").is_none());
    d.press_key(0x20, Mods(Mods::CTRL));
    d.press_key(keysym::LEFT, Mods(0));
    d.click(Role::Button, "print").unwrap();
    assert_eq!(doc.borrow().text(), "pri");
}

#[test]
fn escape_dismisses_pending_database_completion_and_keeps_copy_working() {
    use lince_content::text::keys::keysym;
    use lince_content::vocab::Mods;
    use lince_ide::runs::LinguaMatch;
    for open in [active, active_file] {
        let (mut d, doc) = open();
        let len = doc.borrow().rope.len_chars();
        editor::replace(d.w(), &doc, 1, 0..len, "@ap");
        pause(&mut d);
        let lookup = request_id(&d, "lingua-lookup");
        d.press_key(keysym::ESCAPE, Mods(0));
        assert!(!d.c.w.store.runs.knows(lookup));
        reply(
            &mut d,
            lookup,
            Reply::new(vec![LinguaMatch {
                label: "@apples".into(),
                token: "@apples".into(),
            }]),
        );
        assert!(d.find(Role::Button, "@apples").is_none());
        d.press_key(keysym::LOWER_A, Mods(Mods::CTRL));
        d.press_key(keysym::LOWER_C, Mods(Mods::CTRL));
        d.pump();
        assert!(d.c.w.selections.values().any(|s| &**s == "@ap"));
        assert_eq!(doc.borrow().text(), "@ap");
    }
}

#[test]
fn escape_before_the_timer_does_not_cancel_checks_or_reopen_old_suggestions() {
    use lince_content::text::keys::keysym;
    use lince_content::vocab::Mods;
    use lince_ide::runs::LinguaMatch;
    for open in [active, active_file] {
        let (mut d, doc) = open();
        let len = doc.borrow().rope.len_chars();
        editor::replace(d.w(), &doc, 1, 0..len, "#fr");
        d.pump();
        d.press_key(keysym::ESCAPE, Mods(0));
        pause(&mut d);
        assert!(!d.c.w.store.out.iter().any(|request| matches!(request,
            Request::Run {spec, ..} if spec.contains("lingua-lookup"))));
        assert!(d.c.w.store.runs.knows(request_id(&d, "\"format\":false")));
        d.press_key(keysym::SPACE, Mods(Mods::CTRL));
        let old = request_id(&d, "lingua-lookup");
        d.press_key(keysym::SPACE, Mods(Mods::CTRL));
        let new = request_id(&d, "lingua-lookup");
        assert_ne!(old, new);
        let matches = |s: &str| {
            Reply::new(vec![LinguaMatch {
                label: s.into(),
                token: s.into(),
            }])
        };
        reply(&mut d, new, matches("#fruit"));
        reply(&mut d, old, matches("#friday"));
        assert!(d.find(Role::Button, "#friday").is_none());
        d.click(Role::Button, "#fruit").unwrap();
        assert_eq!(doc.borrow().text(), "#fruit");
    }
}
