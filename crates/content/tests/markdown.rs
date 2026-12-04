//! Markdown blocks through the stage double (`05b` §6, C-85): a body's blocks as rows (text with
//! colour spans, list markers, a task's checkbox, a code block's monospace lines, a table row's
//! cells); a long body as a measured virtual list in which only the blocks near the viewport
//! have rows, and an edit rebuilds only the blocks it changed.

use lince_content::harness::{StageDouble, headless_content};
use lince_content::markdown::{Block, MdLook, TaskFn, parse};
use lince_content::reactive::RtExt;
use lince_content::rows::Role;
use lince_content::style::{LayoutStyle, Sizing, TextStyle, Visual, rgba};
use lince_content::text::face_from_bytes;
use lince_content::world::World;
use lince_wire::{FontDb, Lod};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

const LATO: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/assets/fonts/Lato/Lato-Regular.ttf"
));
const MONO: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/assets/fonts/DejaVuSans/DejaVuSansMono.ttf"
));

const INK: u32 = rgba(28, 30, 36, 255);

fn look() -> MdLook {
    MdLook {
        body: TextStyle {
            face: 0,
            size: 13.0,
            line_height: 1.3,
            colour: INK,
        },
        mono: TextStyle {
            face: 1,
            size: 12.0,
            line_height: 1.35,
            colour: INK,
        },
        strong: rgba(0, 0, 0, 255),
        emphasis: rgba(80, 80, 96, 255),
        link: rgba(70, 120, 230, 255),
        code: rgba(170, 64, 40, 255),
        muted: rgba(96, 102, 116, 255),
        code_fill: rgba(240, 241, 245, 255),
        rule: rgba(214, 217, 224, 255),
    }
}

fn double() -> StageDouble {
    let mut db = FontDb::default();
    db.push(face_from_bytes(Arc::new(LATO.to_vec()), 0).unwrap());
    db.push(face_from_bytes(Arc::new(MONO.to_vec()), 0).unwrap());
    let (c, block) = headless_content(Arc::new(db)).unwrap();
    StageDouble::new(c, block, [1600.0, 1000.0])
}

/// Every text a subtree shows, in tree order.
fn texts(d: &StageDouble, item: u32) -> Vec<String> {
    let Some(root) = d.c.w.items.get(&item).map(|i| i.root) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        if let Some(t) = d.c.w.rows.text.get(&n) {
            out.push(t.text.to_string());
        }
        let kids: Vec<_> = d.c.w.rows.children(n).collect();
        stack.extend(kids.into_iter().rev());
    }
    out
}

const BODY: &str = "# Groceries\n\nBuy **fresh** things, see [the list](x).\n\n- [ ] milk\n- [x] bread\n- eggs\n\n```\nlet total = 3;\n  indented();\n```\n\n| item | price |\n|---|---|\n| milk | 2 |\n";

#[test]
fn a_body_is_shown_as_block_rows() {
    let mut d = double();
    let toggled: Rc<RefCell<Vec<String>>> = Rc::default();
    let t2 = toggled.clone();
    d.w().add_item(
        1,
        "Card",
        Rc::new(move |w: &mut World, _, root| {
            let blocks = parse(BODY);
            let t3 = t2.clone();
            let on_task: TaskFn =
                Rc::new(move |_w: &mut World, b: &Block| t3.borrow_mut().push(b.text.to_string()));
            w.markdown(
                root,
                LayoutStyle::column().w(Sizing::Fill(1.0)).pad(8.0),
                &blocks,
                &look(),
                Some(on_task),
            );
        }),
    );
    d.place(1, [0.0, 0.0], [420.0, 600.0], Lod::Live);
    d.pump();
    d.attach();
    let t = texts(&d, 1);
    for want in [
        "Groceries",
        "Buy fresh things, see the list.",
        "milk",
        "bread",
        "\u{2022}",
        "eggs",
        "let total = 3;",
        "  indented();",
        "item",
        "price",
        "2",
    ] {
        assert!(t.iter().any(|x| x == want), "{want:?} is shown: {t:?}");
    }
    let milk = d.find(Role::CheckBox, "milk").expect("a checkbox for milk");
    let _ = milk;
    assert!(d.find(Role::CheckBox, "bread").is_some());
    d.click(Role::CheckBox, "milk").expect("pressed");
    assert_eq!(*toggled.borrow(), vec!["milk".to_string()]);
    let mono_lines =
        d.c.w
            .rows
            .text
            .values()
            .filter(|td| td.mono.is_some())
            .count();
    assert_eq!(mono_lines, 2);
    assert!(d.glyph_count(1) > 50);
}

/// A long body: a measured list in which only the blocks near the viewport have rows; an edit of
/// one block rebuilds that block's row only.
#[test]
fn a_long_body_builds_only_what_shows_and_an_edit_rebuilds_one_block() {
    let mut d = double();
    let src: String = (0..2_000)
        .map(|i| {
            if i % 50 == 0 {
                format!("## Part {i}\n\n")
            } else {
                format!(
                    "Paragraph {i} says something about item {} and more words to wrap it.\n\n",
                    i * 7
                )
            }
        })
        .collect();
    type Blocks = lince_content::reactive::Signal<Arc<[Block]>>;
    let blocks_sig: Rc<RefCell<Option<Blocks>>> = Rc::default();
    let b2 = blocks_sig.clone();
    let first = parse(&src);
    assert_eq!(first.len(), 2_000);
    d.w().add_item(
        1,
        "Document",
        Rc::new(move |w: &mut World, _, root| {
            let s = w.signal(Arc::<[Block]>::from(first.clone()));
            *b2.borrow_mut() = Some(s);
            w.markdown_list(
                root,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0)),
                Visual::NONE,
                s,
                look(),
                None,
            );
        }),
    );
    d.place(1, [0.0, 0.0], [640.0, 720.0], Lod::Live);
    d.pump();
    let list = *d.c.w.lists.keys().next().expect("a list");
    let rows = d.c.w.lists[&list].rows.len();
    assert!(
        rows < 120,
        "only the blocks near the viewport have rows: {rows}"
    );
    assert!(texts(&d, 1).iter().any(|t| t == "Part 0"));
    let built = d.c.w.stats.nodes_built;
    let mut next = parse(&src.replacen("Paragraph 3 says", "Paragraph 3 now says", 1));
    assert_eq!(next.len(), 2_000);
    let s = blocks_sig.borrow().expect("the signal");
    next.truncate(2_000);
    d.c.w.set(s, Arc::from(next));
    d.pump();
    let rebuilt = d.c.w.stats.nodes_built - built;
    assert!(rebuilt <= 4, "the edited block's row only: {rebuilt} nodes");
    assert!(
        texts(&d, 1)
            .iter()
            .any(|t| t.starts_with("Paragraph 3 now says"))
    );
    d.w().list_scroll_to(list, 1_500);
    d.pump();
    assert!(
        texts(&d, 1)
            .iter()
            .any(|t| t.starts_with("Paragraph 1500 ") || t.starts_with("Paragraph 1501 "))
    );
}

/// Strong text is set in the family's bold face and emphasised text in its italic one (C-101);
/// a heading is bold throughout.
#[test]
fn strong_and_emphasis_are_set_in_their_faces() {
    let dir = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../institute/assets/fonts/Lato/"
    );
    let mut db = FontDb::default();
    db.push(face_from_bytes(Arc::new(LATO.to_vec()), 0).unwrap());
    db.push(face_from_bytes(Arc::new(MONO.to_vec()), 0).unwrap());
    for f in ["Lato-Bold.ttf", "Lato-Italic.ttf"] {
        db.push(face_from_bytes(Arc::new(std::fs::read(format!("{dir}{f}")).unwrap()), 0).unwrap());
    }
    let (c, block) = headless_content(Arc::new(db)).unwrap();
    let mut d = StageDouble::new(c, block, [1600.0, 1000.0]);
    let body = "# Plan\n\nBuy **milk** and *bread* today.\n";
    d.w().add_item(
        1,
        "Notes",
        Rc::new(move |w: &mut World, _, root| {
            let col = w.node(
                root,
                lince_content::rows::NodeKind::Box,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0))
                    .pad(8.0),
                Visual::NONE,
            );
            w.markdown(
                col,
                LayoutStyle::column().w(Sizing::Fill(1.0)),
                &parse(body),
                &look(),
                None,
            );
        }),
    );
    d.place(1, [0.0, 0.0], [600.0, 300.0], Lod::Live);
    d.pump();
    let faces_of = |d: &StageDouble, text: &str| -> Vec<u16> {
        let (_, td) =
            d.c.w
                .rows
                .text
                .iter()
                .find(|(_, t)| &*t.text == text)
                .expect("the text node");
        td.layout
            .as_ref()
            .expect("laid out")
            .glyphs
            .iter()
            .map(|g| g.face)
            .collect()
    };
    let line = faces_of(&d, "Buy milk and bread today.");
    assert_eq!(
        line,
        [vec![0; 3], vec![2; 4], vec![0; 3], vec![3; 5], vec![0; 6]].concat()
    );
    assert!(
        faces_of(&d, "Plan").iter().all(|f| *f == 2),
        "a heading in the bold face"
    );
}

/// C-128 (Boards' streamed replies, `05aa`): a block that only grew — the same kind, nesting,
/// number and task state — is shown in the rows made for it before: its label takes the new
/// text, styles and name, and nothing is made again; in a row of its own chunk, only that chunk
/// is encoded again. Another shape is refused, to be made again.
#[test]
fn a_growing_block_is_updated_in_place_in_a_chunk_of_its_own() {
    let mut d = double();
    let row: Rc<std::cell::Cell<lince_content::rows::NodeIdx>> =
        Rc::new(std::cell::Cell::new(lince_content::rows::NIL));
    let r2 = row.clone();
    d.w().add_item(
        1,
        "Message",
        Rc::new(move |w: &mut World, _, root| {
            let blocks = parse("A first paragraph.\n\nThe answer is");
            w.md_block(root, &blocks[0], &look(), None);
            r2.set(w.md_block_owned(root, &blocks[1], &look(), None));
        }),
    );
    d.place(1, [0.0, 0.0], [500.0, 300.0], Lod::Live);
    d.pump();
    d.attach();
    let was = parse("A first paragraph.\n\nThe answer is").pop().unwrap();
    let (built, chunks) = (d.c.w.stats.nodes_built, d.c.w.stats.chunks_encoded);
    let now = parse("A first paragraph.\n\nThe answer is **forty-two**")
        .pop()
        .unwrap();
    assert!(d.w().md_block_update(row.get(), &was, &now, &look()));
    d.pump();
    assert_eq!(
        texts(&d, 1),
        vec![
            "A first paragraph.".to_string(),
            "The answer is forty-two".to_string()
        ]
    );
    assert_eq!(d.c.w.stats.nodes_built, built, "nothing made again");
    assert_eq!(
        d.c.w.stats.chunks_encoded - chunks,
        1,
        "the block's own chunk alone"
    );
    let label = d.c.w.rows.children(row.get()).last().unwrap();
    assert!(d.c.w.rows.text[&label].faces.as_ref().is_some_and(|f| {
        f.iter()
            .any(|(r, b)| r.start == 14 && *b == lince_content::text::face_bits::BOLD)
    }));
    let heading = parse("# The answer").pop().unwrap();
    assert!(!d.w().md_block_update(row.get(), &now, &heading, &look()));
    let item = parse("- [ ] buy").pop().unwrap();
    let grown = parse("- [ ] buy milk").pop().unwrap();
    let r3: Rc<std::cell::Cell<lince_content::rows::NodeIdx>> =
        Rc::new(std::cell::Cell::new(lince_content::rows::NIL));
    let r4 = r3.clone();
    let it = item.clone();
    d.w().add_item(
        2,
        "Task",
        Rc::new(move |w: &mut World, _, root| {
            r4.set(w.md_block(root, &it, &look(), None));
        }),
    );
    d.place(2, [0.0, 400.0], [500.0, 100.0], Lod::Live);
    d.pump();
    assert!(d.w().md_block_update(r3.get(), &item, &grown, &look()));
    d.pump();
    assert!(
        d.find(Role::CheckBox, "buy milk").is_some(),
        "the checkbox is named by the new text"
    );
}
