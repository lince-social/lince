//! A multi-line field's paragraphs as rows, through the stage double (C-131): only the
//! paragraphs near what can be seen have rows; a key lays out and draws the paragraph it is in;
//! a caret that moves draws nothing; the rows follow the scroll container that holds the field,
//! and the caret is brought into view; undo, the input method and assistive technology see the
//! field as before.

use lince_content::bus::{FieldCatalogue, Patch, Value};
use lince_content::harness::{StageDouble, headless_content};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing, TextStyle, Visual, rgba};
use lince_content::text::face_from_bytes;
use lince_content::text::keys::keysym;
use lince_content::world::{FieldBinding, World};
use lince_wire::{FontDb, ImeEvent, Lod, Mods};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

const LATO: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/assets/fonts/Lato/Lato-Regular.ttf"
));

fn double() -> StageDouble {
    let mut db = FontDb::default();
    db.push(face_from_bytes(Arc::new(LATO.to_vec()), 0).unwrap());
    let (c, block) = headless_content(Arc::new(db)).unwrap();
    let mut d = StageDouble::new(c, block, [1280.0, 800.0]);
    d.w().schema = FieldCatalogue::new(&[("head", 1), ("body", 2)]);
    d
}

fn ink(size: f32) -> TextStyle {
    TextStyle {
        face: 0,
        size,
        line_height: 1.3,
        colour: rgba(20, 22, 28, 255),
    }
}

fn body(paragraphs: usize) -> String {
    (0..paragraphs)
        .map(|k| format!("Paragraph {k}, some text.\n"))
        .collect()
}

/// An editor as a Record view's description has it: a scroll container 280 px tall holding a
/// multi-line field as tall as its text. Returns the field.
fn editor(d: &mut StageDouble, text: &str, binding: FieldBinding) -> NodeIdx {
    let field = Rc::new(Cell::new(0));
    let (f2, text) = (field.clone(), text.to_string());
    d.w().add_item(
        1,
        "Editor",
        Rc::new(move |w: &mut World, _, root| {
            let scroll = w.node(
                root,
                NodeKind::Scroll,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fixed(280.0))
                    .scroll_y(),
                Visual {
                    fill: rgba(255, 255, 255, 255),
                    ..Visual::NONE
                },
            );
            let f = w.field(
                scroll,
                LayoutStyle::default().w(Sizing::Fill(1.0)).pad(6.0),
                Visual::NONE,
                ink(14.0),
                binding,
                true,
            );
            w.semantics(
                f,
                Semantics {
                    role: Role::TextInput,
                    name: Some("Body".into()),
                    ..Default::default()
                },
            );
            if let Some(fs) = w.fields.get_mut(&f) {
                fs.field.max_chars = 100_000;
            }
            if binding == FieldBinding::Local {
                w.set_field_text(f, &text);
            }
            f2.set(f);
        }),
    );
    d.place(1, [0.0, 0.0], [520.0, 400.0], Lod::Live);
    d.pump();
    field.get()
}

/// The paragraphs that have rows.
fn rows(d: &StageDouble, f: NodeIdx) -> (u32, u32) {
    d.c.w.fields[&f]
        .rows
        .as_ref()
        .expect("a multi-line field has rows")
        .range()
}

fn focus(d: &mut StageDouble, f: NodeIdx) {
    d.focus = Some(1);
    d.w().set_focus(Some(f));
    d.pump();
}

fn key(d: &mut StageDouble, ks: u32, mods: u32) {
    d.key(ks, Mods(mods), None);
    d.pump();
}

/// Only the paragraphs near the scroll container's viewport have rows; a key lays out and draws
/// its own paragraph and nothing else; an arrow key draws no text at all; a line break moves the
/// rows below it without drawing them again.
#[test]
fn a_key_lays_out_and_draws_the_paragraph_it_is_in() {
    let mut d = double();
    let text = body(2_000);
    let f = editor(&mut d, &text, FieldBinding::Local);
    let (first, last) = rows(&d, f);
    assert_eq!(first, 0);
    assert!(
        (15..80).contains(&last),
        "the paragraphs in view and a margin have rows, of 2,000: {last}"
    );
    let laid = d.c.w.text.stats.paragraphs;
    assert!(laid < 120, "only those were laid out: {laid}");
    let h = d.c.w.rows.lbox[f as usize].h;
    assert!(
        (h - 2_001.0 * 18.2 - 12.0).abs() < 40.0,
        "the field's height: {h}"
    );
    let r = d.node_rect(f).unwrap();
    d.click_at([r[0] + 60.0, r[1] + 6.0 + 2.0 * 18.2 + 9.0]);
    d.pump();
    let caret = d.c.w.fields[&f].field.selection_bytes().0;
    let third = text.find("Paragraph 2,").unwrap();
    assert!(
        caret > third && caret < third + 24,
        "the caret in the third paragraph: {caret} (it starts at {third})"
    );
    let (laid, chunks, prims, built) = (
        d.c.w.text.stats.paragraphs,
        d.c.w.stats.chunks_encoded,
        d.c.w.stats.prims_encoded,
        d.c.w.stats.nodes_built,
    );
    d.type_keys("x");
    d.pump();
    assert_eq!(
        d.c.w.text.stats.paragraphs - laid,
        1,
        "one paragraph laid out for a key"
    );
    assert!(
        d.c.w.stats.chunks_encoded - chunks <= 2,
        "its row and the field's chunk: {}",
        d.c.w.stats.chunks_encoded - chunks
    );
    assert!(
        d.c.w.stats.prims_encoded - prims < 40,
        "a paragraph's glyphs, not the text's: {}",
        d.c.w.stats.prims_encoded - prims
    );
    assert_eq!(d.c.w.stats.nodes_built, built, "no row made");
    assert_eq!(d.c.w.field_text(f).map(str::len), Some(text.len() + 1));
    let (laid, prims) = (d.c.w.text.stats.paragraphs, d.c.w.stats.prims_encoded);
    key(&mut d, keysym::RIGHT, 0);
    key(&mut d, keysym::DOWN, 0);
    assert_eq!(
        d.c.w.text.stats.paragraphs, laid,
        "a caret that moves lays nothing out"
    );
    assert!(
        d.c.w.stats.prims_encoded - prims <= 4,
        "and draws no text: {}",
        d.c.w.stats.prims_encoded - prims
    );
    let (chunks, prims) = (d.c.w.stats.chunks_encoded, d.c.w.stats.prims_encoded);
    key(&mut d, keysym::RETURN, 0);
    assert_eq!(d.c.w.fields[&f].field.area().para_count(), 2_002);
    assert!(
        d.c.w.stats.chunks_encoded - chunks <= 4,
        "the two paragraphs, the field's chunk: {}",
        d.c.w.stats.chunks_encoded - chunks
    );
    assert!(
        d.c.w.stats.prims_encoded - prims < 60,
        "{}",
        d.c.w.stats.prims_encoded - prims
    );
    key(&mut d, keysym::BACKSPACE, 0);
    assert_eq!(d.c.w.fields[&f].field.area().para_count(), 2_001);
    assert!(d.glyph_count(1) > 300, "{}", d.glyph_count(1));
}

/// The rows follow the scroll container: the wheel brings the paragraphs it shows into existence
/// and lets the far ones go; the caret moved to the text's end brings itself into view.
#[test]
fn rows_follow_the_scroll_container_and_the_caret_is_brought_into_view() {
    let mut d = double();
    let text = body(2_000);
    let f = editor(&mut d, &text, FieldBinding::Local);
    let r = d.node_rect(f).unwrap();
    for _ in 0..10 {
        assert!(
            d.wheel([r[0] + 40.0, r[1] + 100.0], 6.0 * 18.2),
            "the scroll container takes the wheel"
        );
        d.pump();
    }
    let (first, last) = rows(&d, f);
    assert!(
        first > 30 && first < 60 && last > 75,
        "the rows are where the viewport is: {first}..={last}"
    );
    let live = d.c.w.rows.len();
    focus(&mut d, f);
    key(&mut d, keysym::END, Mods::CTRL);
    d.pump();
    let (first, last) = rows(&d, f);
    assert_eq!(last, 2_000, "the last paragraph has a row");
    assert!(first > 1_950, "{first}");
    assert!(
        d.c.w.rows.len() <= live + 40,
        "rows are reused, not kept: {} from {live}",
        d.c.w.rows.len()
    );
    let caret = d.c.w.fields[&f].rows.as_ref().unwrap().caret;
    assert!(
        d.visible(caret) || d.node_rect(caret).is_some_and(|c| c[1] >= r[1] - 1.0),
        "the caret is shown"
    );
    let c = d.node_rect(caret).unwrap();
    let scroll_box = d.node_rect(d.c.w.rows.parent[f as usize]).unwrap();
    assert!(
        c[1] >= scroll_box[1] - 0.5 && c[1] + c[3] <= scroll_box[1] + scroll_box[3] + 0.5,
        "the caret {c:?} inside the viewport {scroll_box:?}"
    );
    d.type_keys("z");
    d.pump();
    assert!(d.c.w.field_text(f).unwrap().ends_with("\nz"));
    key(&mut d, keysym::LOWER_A, Mods::CTRL);
    d.type_keys("y");
    d.pump();
    assert_eq!(d.c.w.field_text(f), Some("y"));
    assert_eq!(rows(&d, f), (0, 0));
    assert!(
        d.c.w.rows.lbox[f as usize].h < 40.0,
        "the field is one line tall again"
    );
}

/// A field on a text session: its edits are the session's operations, another replica's edit
/// lands in its paragraph, and Ctrl+Z undoes across a line break.
#[test]
fn a_session_field_edits_undoes_and_takes_remote_operations_by_paragraph() {
    let mut d = double();
    let text = body(300);
    d.w().store_patch(&Patch {
        record: 7,
        rev: 1,
        field: 2,
        value: Value::Text(text.clone().into()),
    });
    let f = editor(
        &mut d,
        &text,
        FieldBinding::Cell {
            record: 7,
            field: 2,
        },
    );
    assert_eq!(d.c.w.field_text(f), Some(text.as_str()));
    focus(&mut d, f);
    key(&mut d, keysym::HOME, Mods::CTRL);
    d.type_keys("ab");
    d.pump();
    key(&mut d, keysym::RETURN, 0);
    d.type_keys("c");
    d.pump();
    let now = d.c.w.field_text(f).unwrap().to_string();
    assert!(now.starts_with("ab\ncParagraph 0,"), "{:?}", &now[..24]);
    assert_eq!(
        &*d.c.w.cell(7, 2).display(),
        now.as_str(),
        "the cell shows the session's text"
    );
    let at = now.find("Paragraph 200,").unwrap();
    let laid = d.c.w.text.stats.paragraphs;
    d.w().edit_text(7, 2, at, 9, "Section");
    d.pump();
    assert!(
        d.c.w
            .field_text(f)
            .unwrap()
            .contains("\nSection 200, some text.\n")
    );
    assert!(
        d.c.w.text.stats.paragraphs - laid <= 1,
        "a paragraph out of view is not laid out: {}",
        d.c.w.text.stats.paragraphs - laid
    );
    assert_eq!(
        d.c.w.fields[&f].field.selection_bytes().0,
        4,
        "the caret keeps its place"
    );
    for _ in 0..4 {
        key(&mut d, keysym::LOWER_Z, Mods::CTRL);
    }
    assert_eq!(
        d.c.w.field_text(f),
        Some(text.as_str()),
        "undone to the text it began with"
    );
    assert_eq!(d.c.w.fields[&f].field.area().para_count(), 301);
    key(&mut d, keysym::LOWER_Z, Mods::CTRL | Mods::SHIFT);
    assert!(
        d.c.w.field_text(f).unwrap().starts_with("abParagraph 0,"),
        "redone"
    );
}

/// The input method composes inside a paragraph: the preedit is shown underlined in that
/// paragraph's row and is no text until it is committed.
#[test]
fn the_input_method_composes_in_a_paragraph() {
    let mut d = double();
    let text = body(40);
    let f = editor(&mut d, &text, FieldBinding::Local);
    focus(&mut d, f);
    key(&mut d, keysym::HOME, Mods::CTRL);
    key(&mut d, keysym::DOWN, 0);
    let glyphs = d.glyph_count(1);
    d.ime(ImeEvent::Preedit {
        text: "nih".into(),
        cursor: Some((3, 3)),
    });
    d.pump();
    assert_eq!(
        d.c.w.field_text(f),
        Some(text.as_str()),
        "a preedit is not text"
    );
    assert!(d.c.w.fields[&f].field.is_composing());
    assert_eq!(
        d.glyph_count(1),
        glyphs + 3,
        "the preedit is drawn in its paragraph"
    );
    let ime = d.ime.clone().expect("the input method's state");
    assert!(
        ime.caret[1] > 18.0 && ime.caret[1] < 40.0,
        "its popup avoids the second line: {:?}",
        ime.caret
    );
    d.ime(ImeEvent::Commit {
        text: "日本".into(),
    });
    d.pump();
    assert!(d.c.w.field_text(f).unwrap().contains("\n日本Paragraph 1,"));
    assert!(!d.c.w.fields[&f].field.is_composing());
    let (around, head, _) = d
        .ime
        .clone()
        .unwrap()
        .surrounding
        .expect("the surrounding text");
    assert_eq!(&*around, d.c.w.field_text(f).unwrap());
    assert_eq!(
        head as usize,
        text.find("Paragraph 1,").unwrap() + "日本".len()
    );
}

/// Assistive technology gets the runs of the paragraphs that have rows, the caret among them; a
/// key sends its paragraph's runs again and no other's; SetTextSelection moves the caret.
#[test]
fn a_screen_reader_reads_the_rows_and_follows_the_caret() {
    let mut d = double();
    let text = body(500);
    let f = editor(&mut d, &text, FieldBinding::Local);
    focus(&mut d, f);
    key(&mut d, keysym::HOME, Mods::CTRL);
    d.attach_reader();
    d.pump();
    let updates = d.c.take_access_updates();
    let nodes: Vec<(accesskit::NodeId, &accesskit::Node)> = updates
        .iter()
        .flat_map(|u| u.nodes.iter().map(|(id, n)| (*id, n)))
        .collect();
    let (input, node) = nodes
        .iter()
        .rev()
        .find(|(_, n)| n.role() == accesskit::Role::MultilineTextInput)
        .copied()
        .expect("the field, a multi-line text input");
    assert!(
        node.value().is_none(),
        "its text is its runs, not a copy of the whole"
    );
    let runs: Vec<&accesskit::Node> = node
        .children()
        .iter()
        .filter_map(|c| nodes.iter().rev().find(|(id, _)| id == c).map(|(_, n)| *n))
        .collect();
    assert!(runs.len() >= 16 && runs.iter().all(|r| r.role() == accesskit::Role::TextRun));
    let read: String = runs.iter().filter_map(|r| r.value()).collect();
    let (first, last) = rows(&d, f);
    let shown: String = (first..=last)
        .map(|k| format!("Paragraph {k}, some text.\n"))
        .collect();
    assert_eq!(
        read, shown,
        "the runs are the text of the paragraphs that have rows, breaks included"
    );
    assert!(
        runs.iter().all(|r| !r.value().unwrap_or("").is_empty()),
        "no run for the empty line Parley lays after a break"
    );
    let sel = node.text_selection().expect("the caret");
    assert_eq!(
        (sel.focus.node, sel.focus.character_index),
        (node.children()[0], 0),
        "at the text's start"
    );
    d.type_keys("x");
    d.pump();
    let updates = d.c.take_access_updates();
    let sent: Vec<&accesskit::Node> = updates
        .iter()
        .flat_map(|u| u.nodes.iter())
        .filter(|(_, n)| n.role() == accesskit::Role::TextRun)
        .map(|(_, n)| n)
        .collect();
    assert_eq!(sent.len(), 1, "one paragraph's run sent again");
    assert_eq!(sent[0].value(), Some("xParagraph 0, some text.\n"));
    let field_now = updates
        .iter()
        .flat_map(|u| u.nodes.iter())
        .rev()
        .find(|(id, _)| *id == input)
        .map(|(_, n)| n)
        .expect("the field again");
    assert_eq!(
        field_now.children().len(),
        runs.len(),
        "with every run named"
    );
    assert_eq!(
        field_now.text_selection().map(|s| s.focus.character_index),
        Some(1)
    );
    let at = accesskit::TextPosition {
        node: field_now.children()[2],
        character_index: 4,
    };
    d.c.access_request(accesskit::ActionRequest {
        action: accesskit::Action::SetTextSelection,
        target_tree: accesskit::TreeId::ROOT,
        target_node: input,
        data: Some(accesskit::ActionData::SetTextSelection(
            accesskit::TextSelection {
                anchor: at,
                focus: at,
            },
        )),
    });
    d.pump();
    let want = d.c.w.field_text(f).unwrap().find("Paragraph 2,").unwrap() + 4;
    assert_eq!(d.c.w.fields[&f].field.selection_bytes(), (want, want));
}
