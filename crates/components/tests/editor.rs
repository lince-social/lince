//! The code editor through the stage double (`05ae` B): typing into a 400,000-line file reads
//! one line; syntax colours come from a job a turn later; Return keeps the indentation; undo and
//! redo; copy and paste; two editors of one document.

use lince_components::editor::{Doc, EditorDef, Syntax, Token, editor};
use lince_components::{Components, Kind as Component};
use lince_content::harness::{StageDouble, headless_content};
use lince_content::rows::NodeIdx;
use lince_content::text::face_from_bytes;
use lince_content::text::keys::keysym;
use lince_wire::{FontDb, Kind, Lod, Mods, UiEvent};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

const MONO: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/assets/fonts/DejaVuSans/DejaVuSansMono.ttf"
));

fn double() -> StageDouble {
    let mut db = FontDb::default();
    db.push(face_from_bytes(Arc::new(MONO.to_vec()), 0).unwrap());
    let (c, block) = headless_content(Arc::new(db)).unwrap();
    StageDouble::new(c, block, [1600.0, 800.0])
}

/// An editor of `doc` as item `item` at `x`, 760 × 600.
fn open(d: &mut StageDouble, doc: &Rc<RefCell<Doc>>, item: u32, x: f32) -> NodeIdx {
    d.w().add_item(item, "Editor", editor(doc.clone(), 0, 14.0));
    d.place(item, [x, 0.0], [760.0, 600.0], Lod::Live);
    d.pump();
    d.pump();
    *d.c.w
        .code_views
        .keys()
        .find(|v| d.c.w.rows.item[**v as usize] == item)
        .expect("a code view")
}

fn cell(d: &mut StageDouble) -> f32 {
    d.c.w.text.cell_width(0, 14.0)
}

/// The device point of (line, column) in the editor at `x` (its padding is 4 px, lines 20 px).
fn at(d: &mut StageDouble, x: f32, line: u32, col: f32) -> [f32; 2] {
    let cw = cell(d);
    [x + 4.0 + col * cw, 4.0 + line as f32 * 20.0 + 10.0]
}

fn big_file() -> String {
    let mut s = String::with_capacity(400_000 * 40);
    for i in 0..400_000u32 {
        s.push_str(&format!("fn line_{i}() {{ let x = {i}; }}\n"));
    }
    s
}

fn line(doc: &Rc<RefCell<Doc>>, i: usize) -> String {
    lince_components::editor::line_text(&doc.borrow().rope, i).into_owned()
}

#[test]
fn typing_in_a_large_file_reads_one_line_and_its_colours_follow() {
    let mut d = double();
    let doc = Doc::new(&big_file(), Syntax::Rust, 4);
    let view = open(&mut d, &doc, 1, 0.0);
    let prims = d.prims(1);
    let kw = Token::Keyword.colour(false);
    assert!(
        prims
            .iter()
            .any(|(p, _)| p.kind_bits() == Kind::Glyph as u32 && p.colour == kw),
        "keywords in colour"
    );
    assert!(d.c.w.jobs.stats.finished >= 1);
    let p = at(&mut d, 0.0, 5, 3.0);
    assert!(d.click_at(p));
    d.pump();
    let read = d.c.w.code_stats.lines_read;
    d.type_keys("z");
    d.pump();
    assert_eq!(line(&doc, 5), "fn zline_5() { let x = 5; }");
    let reads = d.c.w.code_stats.lines_read - read;
    assert!(
        (1..=2).contains(&reads),
        "{reads} lines read for one keystroke"
    );
    let marks = d.c.w.code_views[&view].marks;
    assert_eq!(marks.caret, Some((5, 4)));
}

#[test]
fn a_switch_to_a_light_theme_colours_the_code_again_in_the_light_set() {
    use lince_controls::theme::{ColorScheme, ThemeSettings, TokenOverrides, table};
    let mut d = double();
    let doc = Doc::new("fn main() {\n    let x = 1; // one\n}\n", Syntax::Rust, 4);
    open(&mut d, &doc, 1, 0.0);
    let glyphs = |d: &mut StageDouble| {
        d.prims(1)
            .iter()
            .filter(|(p, _)| p.kind_bits() == Kind::Glyph as u32)
            .map(|(p, _)| p.colour)
            .collect::<Vec<_>>()
    };
    let dark = glyphs(&mut d);
    for t in [Token::Keyword, Token::Number, Token::Comment] {
        assert!(dark.contains(&t.colour(false)), "{t:?} in the dark set");
    }
    d.w().set_theme(table(
        &ThemeSettings {
            scheme: ColorScheme::Light,
            ..Default::default()
        },
        None,
        &TokenOverrides::default(),
    ));
    for _ in 0..4 {
        d.pump();
    }
    let light = glyphs(&mut d);
    for t in [Token::Keyword, Token::Number, Token::Comment] {
        assert!(light.contains(&t.colour(true)), "{t:?} in the light set");
        assert!(
            !light.contains(&t.colour(false)),
            "no {t:?} left in the dark set"
        );
    }
}

#[test]
fn return_keeps_the_indentation_and_undo_takes_back_what_was_typed() {
    let mut d = double();
    let doc = Doc::new("fn main() {\n    let x = 1;\n}\n", Syntax::Rust, 4);
    open(&mut d, &doc, 1, 0.0);
    let p = at(&mut d, 0.0, 1, 40.0);
    d.click_at(p);
    d.pump();
    d.press_key(keysym::RETURN, Mods(0));
    d.type_keys("y();");
    d.pump();
    assert_eq!(
        line(&doc, 2),
        "    y();",
        "the new line keeps the indentation"
    );
    d.press_key(keysym::LOWER_Z, Mods(Mods::CTRL));
    d.pump();
    assert_eq!(line(&doc, 2), "    ");
    d.press_key(keysym::LOWER_Z, Mods(Mods::CTRL));
    d.pump();
    assert_eq!(doc.borrow().text(), "fn main() {\n    let x = 1;\n}\n");
    d.press_key(keysym::UPPER_Z, Mods(Mods::CTRL | Mods::SHIFT));
    d.pump();
    assert_eq!(doc.borrow().rope.len_lines(), 5);
    for _ in 0..5 {
        d.press_key(keysym::BACKSPACE, Mods(0));
    }
    d.pump();
    assert_eq!(doc.borrow().text(), "fn main() {\n    let x = 1;\n}\n");
}

#[test]
fn a_selection_is_copied_and_pasted_text_goes_in_at_the_caret() {
    let mut d = double();
    let doc = Doc::new("alpha beta\ngamma\n", Syntax::Plain, 4);
    open(&mut d, &doc, 1, 0.0);
    let p = at(&mut d, 0.0, 0, 6.0);
    d.click_at(p);
    d.pump();
    d.press_key(keysym::END, Mods(Mods::SHIFT));
    d.press_key(keysym::LOWER_C, Mods(Mods::CTRL));
    d.pump();
    let offered = d.c.w.selections.values().any(|t| &**t == "beta");
    assert!(offered, "the selection is on the clipboard");
    d.press_key(keysym::LOWER_V, Mods(Mods::CTRL));
    d.pump();
    d.send(UiEvent::Paste {
        seq: 99,
        item: 1,
        mime: "text/plain".into(),
        data: Arc::from(&b"BETA\nDELTA"[..]),
    });
    d.pump();
    assert_eq!(
        doc.borrow().text(),
        "alpha BETA\nDELTA\ngamma\n",
        "the selection replaced by the paste"
    );
}

/// Editors the Program declares by kind share a document by its key.
#[test]
fn editors_declared_by_kind_share_a_document_by_its_key() {
    let mut d = double();
    let components = Components::install(d.w());
    let def = EditorDef {
        doc: "src/main.rs".into(),
        text: "fn main() {}\n".into(),
        syntax: Syntax::Rust,
        tab: 4,
        face: 0,
        size: 14.0,
    };
    for (item, x) in [(1u32, 0.0f32), (2, 800.0)] {
        let b = components.builder(Component::Editor(EditorDef {
            text: if item == 1 {
                def.text.clone()
            } else {
                "ignored".into()
            },
            ..def.clone()
        }));
        d.w().add_item(item, "Editor", b);
        d.place(item, [x, 0.0], [760.0, 600.0], Lod::Live);
    }
    d.pump();
    let doc = components.docs.doc("src/main.rs").expect("open");
    assert_eq!(
        doc.borrow().text(),
        "fn main() {}\n",
        "the second editor opened the same document"
    );
    assert_eq!(d.c.w.code_views.len(), 2);
}

#[test]
fn two_editors_of_one_document_show_each_others_edits() {
    let mut d = double();
    let doc = Doc::new("one\ntwo\nthree\n", Syntax::Plain, 4);
    let a = open(&mut d, &doc, 1, 0.0);
    let b = open(&mut d, &doc, 2, 800.0);
    let p = at(&mut d, 0.0, 1, 3.0);
    d.click_at(p);
    d.pump();
    d.type_keys("!");
    d.pump();
    let shown = |d: &StageDouble, view: NodeIdx| -> Option<String> {
        let row = d.c.w.lists.get(&view)?.rows.get(&1)?.root;
        let t = d.c.w.rows.children(row).next()?;
        d.c.w.rows.text.get(&t).map(|t| t.text.to_string())
    };
    assert_eq!(shown(&d, a).as_deref(), Some("two!"));
    assert_eq!(
        shown(&d, b).as_deref(),
        Some("two!"),
        "the other editor shows it in the same turn"
    );
}

/// The caret at the end of a long line scrolls the view sideways: the columns that show move with
/// it (a margin to spare) and the caret is drawn inside the view; Home brings the first column
/// back.
#[test]
fn the_view_follows_the_caret_sideways() {
    let mut d = double();
    let long: String = (0..300)
        .map(|i| char::from(b'a' + (i % 26) as u8))
        .collect();
    let doc = Doc::new(&format!("short\n{long}\nend\n"), Syntax::Plain, 4);
    let view = open(&mut d, &doc, 1, 0.0);
    let p = at(&mut d, 0.0, 1, 2.0);
    d.click_at(p);
    d.pump();
    assert_eq!(d.c.w.code_first_col(view), 0, "the start of the line shows");
    d.press_key(keysym::END, Mods(0));
    d.pump();
    let cw = cell(&mut d);
    let cols = ((760.0 - 8.0) / cw).floor() as u32;
    let first = d.c.w.code_first_col(view);
    assert!(
        first > 0 && first <= 300 && 300 < first + cols,
        "column 300 shows: first {first}, {cols} columns"
    );
    assert!(
        300 + lince_components::editor::COL_MARGIN < first + cols + 1,
        "with a margin"
    );
    d.text("xyz");
    d.pump();
    let first2 = d.c.w.code_first_col(view);
    assert!(303 < first2 + cols, "the caret still shows: first {first2}");
    d.press_key(keysym::HOME, Mods(0));
    d.pump();
    assert_eq!(
        d.c.w.code_first_col(view),
        0,
        "Home: the first column again"
    );
}

/// Ctrl+F opens the find bar; what is typed is searched on a worker; Enter selects the next match
/// (wrapping) and the view shows it; Shift+Enter goes back; Escape closes the bar and gives the
/// keyboard back to the text.
#[test]
fn find_selects_the_next_match_and_escape_returns_to_the_text() {
    use lince_content::harness::Wait;
    use lince_content::rows::Role;
    let mut d = double();
    let text: String = (0..2000)
        .map(|i| {
            if i % 500 == 7 {
                format!("needle {i}\n")
            } else {
                format!("hay {i}\n")
            }
        })
        .collect();
    let doc = Doc::new(&text, Syntax::Plain, 4);
    let view = open(&mut d, &doc, 1, 0.0);
    let p = at(&mut d, 0.0, 0, 0.0);
    d.click_at(p);
    d.pump();
    d.press_key(keysym::LOWER_F, Mods(Mods::CTRL));
    d.pump();
    d.attach();
    assert!(
        d.find(Role::TextInput, "Find").is_some(),
        "the find bar opened"
    );
    d.text("needle");
    d.pump();
    d.pump();
    d.attach();
    d.wait(Wait::Visible(Role::Label, "4 matches".into()), 4)
        .expect("four matches");
    let char_of = |line: usize| doc.borrow().rope.line_to_char(line);
    d.press_key(keysym::RETURN, Mods(0));
    d.pump();
    let c = doc.borrow().caret(1).expect("a caret");
    assert_eq!(
        (c.anchor, c.at),
        (Some(char_of(7)), char_of(7) + 6),
        "the first match selected"
    );
    d.press_key(keysym::RETURN, Mods(0));
    d.pump();
    let c = doc.borrow().caret(1).expect("a caret");
    assert_eq!(c.anchor, Some(char_of(507)), "the next one");
    let first_line = d.c.w.lists[&view].offset / d.c.w.code_views[&view].line_h;
    assert!(first_line > 400.0, "the view shows it: line {first_line}");
    d.press_key(keysym::RETURN, Mods(Mods::SHIFT));
    d.pump();
    assert_eq!(
        doc.borrow().caret(1).unwrap().anchor,
        Some(char_of(7)),
        "Shift+Enter goes back"
    );
    d.press_key(keysym::ESCAPE, Mods(0));
    d.pump();
    d.attach();
    assert!(d.find(Role::TextInput, "Find").is_none(), "the bar closed");
    d.text("X");
    d.pump();
    assert!(
        doc.borrow().text().contains("needleX 7") || doc.borrow().text().contains("X"),
        "typing goes to the text again"
    );
}

/// A document opened from a file the user granted: empty until the bytes land, then their text;
/// Ctrl+S writes it back with the stamp of what was read, and a refusal (the file changed on disk)
/// is what the editor says.
#[test]
fn a_file_opens_from_its_grant_and_saves_guarded_by_its_stamp() {
    use lince_content::bus::{Body, Envelope, Receipt, Request, SaveOutcome, file_stamp};
    use lince_content::rows::Role;
    let mut d = double();
    let components = Components::install(d.w());
    let def = EditorDef {
        doc: "notes".into(),
        text: "".into(),
        syntax: Syntax::Plain,
        tab: 4,
        face: 0,
        size: 14.0,
    };
    let doc = components
        .docs
        .open_file(d.w(), &def, "files/notes.txt".into());
    let fid = d.c.w.store.out.iter().find_map(|r| match r {
        Request::Fetch { id, source, .. } if &**source == "files/notes.txt" => Some(*id),
        _ => None,
    });
    let fid = fid.expect("the file is fetched through its grant");
    open(&mut d, &doc, 1, 0.0);
    let read: &[u8] = b"hello\nworld\n";
    d.w().apply_envelope(&Envelope {
        stamp: 1,
        body: Body::Fetched {
            id: fid,
            result: Ok(Arc::from(read)),
        },
    });
    d.pump();
    assert_eq!(doc.borrow().text(), "hello\nworld\n");
    let p = at(&mut d, 0.0, 0, 5.0);
    d.click_at(p);
    d.pump();
    d.text("!");
    d.pump();
    d.press_key(keysym::LOWER_S, Mods(Mods::CTRL));
    d.pump();
    let save = d.c.w.store.out.iter().find_map(|r| match r {
        Request::SaveFile {
            id,
            target,
            bytes,
            expect,
        } if &**target == "files/notes.txt" => Some((*id, bytes.clone(), *expect)),
        _ => None,
    });
    let (sid, bytes, expect) = save.unwrap_or_else(|| {
        panic!(
            "a guarded save: {:?} / file {:?} / text {:?}",
            d.c.w
                .store
                .out
                .iter()
                .map(|r| format!("{r:?}").chars().take(60).collect::<String>())
                .collect::<Vec<_>>(),
            doc.borrow().file,
            doc.borrow().text()
        )
    });
    assert_eq!(&*bytes, b"hello!\nworld\n");
    assert_eq!(
        expect,
        Some(file_stamp(read)),
        "guarded by the stamp of what was read"
    );
    d.w().apply_envelope(&Envelope {
        stamp: 2,
        body: Body::Receipt(Receipt::Saved {
            id: sid,
            outcome: SaveOutcome::Changed(Arc::from(
                "the file changed on disk since it was opened",
            )),
        }),
    });
    d.pump();
    d.attach();
    let shown = d
        .find(Role::Label, "file status")
        .and_then(|n| d.c.w.text_of(n))
        .unwrap_or_default();
    assert_eq!(
        &*shown,
        "Not saved: the file changed on disk since it was opened"
    );
    d.press_key(keysym::LOWER_S, Mods(Mods::CTRL));
    d.pump();
    let sid2 = d.c.w.store.out.iter().rev().find_map(|r| match r {
        Request::SaveFile { id, .. } => Some(*id),
        _ => None,
    });
    let sid2 = sid2.expect("saved again");
    d.w().apply_envelope(&Envelope {
        stamp: 3,
        body: Body::Receipt(Receipt::Saved {
            id: sid2,
            outcome: SaveOutcome::Accepted { hash: 42 },
        }),
    });
    d.pump();
    let shown = d
        .find(Role::Label, "file status")
        .and_then(|n| d.c.w.text_of(n))
        .unwrap_or_default();
    assert_eq!(&*shown, "Saved");
}

/// Ctrl+O asks the interface's picker for a file (`05u` #40): the granted file opens in the same
/// item through its grant, read with `Fetch` and shown; a picker closed without a choice changes
/// nothing (C-99).
#[test]
fn ctrl_o_opens_the_file_the_user_picks() {
    use lince_content::bus::{Body, Envelope, Request};
    use lince_content::vocab::{FileGrant, FileMode, FileScope};
    use lince_wire::ShellRequest;
    let mut d = double();
    let components = Components::install(d.w());
    let picks = Rc::new(RefCell::new(0));
    let p2 = picks.clone();
    d.w().set_file_picker(Rc::new(move |_w, ask| {
        assert_eq!(
            (ask.requester, ask.mode, ask.scope),
            (1, FileMode::ReadWrite, FileScope::File)
        );
        *p2.borrow_mut() += 1;
        Some(900)
    }));
    let def = EditorDef {
        doc: "scratch".into(),
        text: "scratch text\n".into(),
        syntax: Syntax::Plain,
        tab: 4,
        face: 0,
        size: 14.0,
    };
    d.w()
        .add_item(1, "Code editor", components.builder(Component::Editor(def)));
    d.place(1, [0.0, 0.0], [760.0, 600.0], Lod::Live);
    d.pump();
    d.pump();
    let p = at(&mut d, 0.0, 0, 2.0);
    d.click_at(p);
    d.press_key(0x6f, Mods(Mods::CTRL));
    d.pump();
    assert_eq!(*picks.borrow(), 1, "the picker opened");
    assert!(d.shell.iter().any(|r| matches!(r, ShellRequest::FilePicker { picker: 900, requester: 1, name, .. } if name.as_ref() == "Code editor")));
    d.w().file_picker_closed(900);
    d.pump();
    assert_eq!(
        components.docs.doc("scratch").unwrap().borrow().text(),
        "scratch text\n"
    );
    d.press_key(0x6f, Mods(Mods::CTRL));
    d.pump();
    let source = "file:0123456789abcdef0123456789abcdef";
    d.send(UiEvent::FileGranted {
        item: 1,
        grants: vec![FileGrant {
            source: source.into(),
            name: "main.rs".into(),
            mode: FileMode::ReadWrite,
            scope: FileScope::File,
        }],
    });
    d.pump();
    let fid = d.c.w.store.out.iter().find_map(|r| match r {
        Request::Fetch { id, source: s, .. } if &**s == source => Some(*id),
        _ => None,
    });
    let fid = fid.expect("the picked file is read through its grant");
    d.w().apply_envelope(&Envelope {
        stamp: 1,
        body: Body::Fetched {
            id: fid,
            result: Ok(Arc::from(&b"fn main() {}\n"[..])),
        },
    });
    d.pump();
    d.pump();
    let doc = components.docs.doc(source).expect("the file's document");
    assert_eq!(doc.borrow().text(), "fn main() {}\n");
    assert_eq!(
        doc.borrow().syntax(),
        Syntax::Rust,
        "coloured as its name says"
    );
    assert!(doc.borrow().shown_in(1), "the item now shows the file");
    assert!(
        !components.docs.doc("scratch").unwrap().borrow().shown_in(1),
        "and no longer the scratch document"
    );
    assert!(
        d.shell
            .iter()
            .any(|r| matches!(r, ShellRequest::FilePicker { keep: true, .. })),
        "the grant is asked to be kept"
    );
    let Some(Component::Editor(saved)) = components.settings(&d.c.w, 1) else {
        panic!("the editor saves the file it shows")
    };
    assert_eq!(
        (&*saved.doc, &*saved.text, saved.syntax),
        (source, "", Syntax::Rust)
    );
    let mut d2 = double();
    let components2 = Components::install(d2.w());
    components2.declare(d2.w(), 1, "Code editor", Component::Editor(saved));
    d2.place(1, [0.0, 0.0], [760.0, 600.0], Lod::Live);
    d2.pump();
    let fid = d2.c.w.store.out.iter().find_map(|r| match r {
        Request::Fetch { id, source: s, .. } if &**s == source => Some(*id),
        _ => None,
    });
    let fid = fid.expect("the saved file is read through its grant again");
    d2.w().apply_envelope(&Envelope {
        stamp: 1,
        body: Body::Fetched {
            id: fid,
            result: Ok(Arc::from(&b"fn main() {}\n"[..])),
        },
    });
    d2.pump();
    d2.pump();
    assert_eq!(
        components2
            .docs
            .doc(source)
            .expect("the file's document")
            .borrow()
            .text(),
        "fn main() {}\n"
    );
    assert!(
        components2.settings(&d2.c.w, 1).is_some(),
        "and saves it again"
    );
}

/// An effect's source in the editor (stage DS-83): the check of the text it shows marks the lines
/// with findings in the error colour and says the first under the text; a report for another text
/// (an older revision) is dropped; a check that passed clears them.
#[test]
fn an_effects_check_marks_the_lines_of_the_text_it_checked() {
    use lince_components::editor::{FINDING, effect_doc};
    use lince_content::rows::Role;
    use lince_wire::{EffectDiagnostic, source_revision};
    let mut d = double();
    let components = Components::install(d.w());
    let text = "fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> {\n    loop { }\n    return vec4<f32>(1.0);\n}\n";
    let def = EditorDef {
        doc: effect_doc(5),
        text: text.into(),
        syntax: Syntax::Plain,
        tab: 4,
        face: 0,
        size: 14.0,
    };
    d.w()
        .add_item(1, "Code editor", components.builder(Component::Editor(def)));
    d.place(1, [0.0, 0.0], [760.0, 600.0], Lod::Live);
    d.pump();
    d.pump();
    let view =
        *d.c.w
            .code_views
            .keys()
            .find(|v| d.c.w.rows.item[**v as usize] == 1)
            .expect("a code view");
    d.attach();
    let finding = |d: &mut StageDouble, i: u32| {
        let line = d.c.w.code_line_fn(view).expect("the view's lines");
        let (_, spans) = line(&mut d.c.w, i);
        spans.is_some_and(|s| s.iter().any(|(_, c)| *c == FINDING))
    };
    let status = |d: &mut StageDouble| {
        d.find(Role::Label, "file status")
            .and_then(|n| d.c.w.text_of(n))
            .map(|t| t.to_string())
    };
    assert!(!finding(&mut d, 1));
    let found = vec![EffectDiagnostic {
        line: Some(2),
        column: Some(5),
        message: "A loop is not allowed in an effect.".into(),
    }];
    d.send(UiEvent::EffectChecked {
        effect: 5,
        revision: source_revision("an older text"),
        diagnostics: found.clone(),
    });
    d.send(UiEvent::EffectChecked {
        effect: 6,
        revision: source_revision(text),
        diagnostics: found.clone(),
    });
    d.pump();
    assert!(
        !finding(&mut d, 1),
        "another text's or another effect's report changes nothing"
    );
    d.send(UiEvent::EffectChecked {
        effect: 5,
        revision: source_revision(text),
        diagnostics: found,
    });
    d.pump();
    d.pump();
    assert!(
        finding(&mut d, 1) && !finding(&mut d, 0),
        "the line with the finding, and only it"
    );
    assert_eq!(
        status(&mut d).as_deref(),
        Some("Line 2, column 5: A loop is not allowed in an effect.")
    );
    d.send(UiEvent::EffectChecked {
        effect: 5,
        revision: source_revision(text),
        diagnostics: Vec::new(),
    });
    d.pump();
    d.pump();
    assert!(!finding(&mut d, 1));
    assert_eq!(status(&mut d), None);
}

/// A document of its own (no file) is saved by its owner: Ctrl+S sends `save-document` from the
/// root with its key and text, and the owner's answer shows on the status line.
#[test]
fn ctrl_s_asks_the_owner_of_a_document_of_its_own_to_save_it() {
    use lince_components::editor::{
        DocStore, SAVE_DOCUMENT, SaveDocument, editor_in, saved, set_status,
    };
    use lince_content::reactive::RtExt;
    let mut d = double();
    let docs = Rc::new(DocStore::default());
    let def = EditorDef {
        doc: Arc::from("effect:7"),
        text: Arc::from("fn shade() {}\n"),
        syntax: Syntax::for_name("a.wgsl"),
        tab: 4,
        face: 0,
        size: 14.0,
    };
    let heard: Rc<RefCell<Vec<SaveDocument>>> = Rc::default();
    let h = heard.clone();
    let (root, name) = (d.w().rt.root(), d.w().rt.event_name(SAVE_DOCUMENT));
    d.w().within(root, |w| {
        w.listen(name, move |_, msg| {
            if let Some(s) = msg.payload.downcast_ref::<SaveDocument>() {
                h.borrow_mut().push(s.clone());
            }
        });
    });
    d.w().add_item(1, "Editor", editor_in(def, docs.clone()));
    d.place(1, [0.0, 0.0], [760.0, 600.0], Lod::Live);
    d.pump();
    d.pump();
    let p = at(&mut d, 0.0, 0, 13.0);
    d.click_at(p);
    d.pump();
    d.type_keys("x");
    d.press_key(keysym::LOWER_S, Mods(Mods::CTRL));
    d.pump();
    assert_eq!(
        heard.borrow().as_slice(),
        [SaveDocument {
            key: Arc::from("effect:7"),
            text: Arc::from("fn shade() {}x\n")
        }]
    );
    let doc = docs.doc("effect:7").expect("open");
    set_status(d.w(), &docs, "effect:7", Some(Arc::from("Saving…")));
    saved(
        d.w(),
        &docs,
        "effect:7",
        Err(Arc::from("the rule changed meanwhile")),
    );
    d.pump();
    assert_eq!(
        doc.borrow().text(),
        "fn shade() {}x\n",
        "the text is kept as it is"
    );
}

/// A file granted to the editor (a pick, or a drop onto it) passes the workspace's
/// `GrantedFile` first. A file the workspace takes to another opener (the interface sends a
/// `.ailuros` to the Ailuros Project opener) is not read here until its "Open as text" runs the
/// kept opener; an ordinary `.txt` the workspace leaves alone is read at once. Without the
/// extension, every file is read as before.
#[test]
fn a_project_granted_to_the_editor_is_offered_elsewhere_first_and_text_is_read_at_once() {
    use lince_components::editor::{AsText, GrantedFile};
    use lince_content::bus::Request;
    use lince_content::vocab::{FileGrant, FileMode, FileScope};
    use lince_content::world::World;
    let mut d = double();
    let components = Components::install(d.w());
    let kept: Rc<RefCell<Vec<(String, AsText)>>> = Rc::default();
    let k2 = kept.clone();
    d.w().set_ext(Rc::new(GrantedFile(Rc::new(
        move |_w: &mut World, g: &FileGrant, as_text: AsText| {
            let project = g.name.to_ascii_lowercase().ends_with(".ailuros");
            if project {
                k2.borrow_mut().push((g.name.to_string(), as_text));
            }
            project
        },
    ))));
    let def = EditorDef {
        doc: "scratch".into(),
        text: "scratch text\n".into(),
        syntax: Syntax::Plain,
        tab: 4,
        face: 0,
        size: 14.0,
    };
    d.w()
        .add_item(1, "Code editor", components.builder(Component::Editor(def)));
    d.place(1, [0.0, 0.0], [760.0, 600.0], Lod::Live);
    d.pump();
    let fetched = |d: &StageDouble, source: &str| {
        d.c.w
            .store
            .out
            .iter()
            .any(|r| matches!(r, Request::Fetch { source: s, .. } if &**s == source))
    };
    let grant = |source: &str, name: &str| UiEvent::FileGranted {
        item: 1,
        grants: vec![FileGrant {
            source: source.into(),
            name: name.into(),
            mode: FileMode::Read,
            scope: FileScope::File,
        }],
    };
    let project = "file:0123456789abcdef0123456789abcdef";
    d.send(grant(project, "Head.AILUROS"));
    d.pump();
    assert!(!fetched(&d, project), "the project is offered elsewhere first");
    assert_eq!(kept.borrow().len(), 1, "with the way back to text kept");
    let notes = "file:fedcba9876543210fedcba9876543210";
    d.send(grant(notes, "notes.txt"));
    d.pump();
    assert!(fetched(&d, notes), "ordinary text is read at once");
    assert_eq!(kept.borrow().len(), 1, "and is offered nothing");
    // "Open as text": the kept opener reads the project in this editor, through its grant.
    let (_, as_text) = kept.borrow_mut().remove(0);
    as_text(d.w());
    d.pump();
    assert!(fetched(&d, project), "read as text where it was granted");
}
