mod common;

use common::*;
use lince_content::bus::{ListOp, Request, Row, Value};
use lince_content::harness::StageDouble;
use lince_content::reactive::RtExt;
use lince_content::rows::Role;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::text::keys::keysym;
use lince_content::vocab::{Lod, Mods};
use lince_content::world::World;
use lince_records::host::{AssertionEditor, DatePicker, Threads, WorkLogs, WorkTimer};
use lince_records::view::{Arrangement, ViewDef};
use lince_records::{Kind, Records};
use std::cell::RefCell;
use std::rc::Rc;

const SUB: u32 = 40;
const R: u64 = 7;

fn open(d: &mut StageDouble, r: &Records, item: u32, def: ViewDef) {
    d.w()
        .add_item(item, "Record", r.builder(Kind::RecordView(def)));
    d.place(
        item,
        [(item as f32 - 1.0) * 600.0, 0.0],
        [520.0, 640.0],
        Lod::Live,
    );
    d.pump();
    d.attach();
}

fn milk() -> Row {
    row(
        R,
        &[
            ("head", text("Buy milk")),
            ("slug", text("buy-milk")),
            ("quantity", Value::Int(-1)),
            ("due_date", Value::Date(20_787)),
            ("body", text("# Shopping\n\nTwo litres.")),
        ],
    )
}

fn shown() -> (StageDouble, Records) {
    let (mut d, r) = setup();
    open(&mut d, &r, 1, ViewDef::new(R, SUB));
    snapshot(&mut d, SUB, 1, vec![milk()]);
    d.pump();
    (d, r)
}

fn status(d: &StageDouble) -> String {
    label_text(d, "status").unwrap_or_default()
}

#[test]
fn the_view_opens_one_live_query_for_its_record_and_shows_loading_until_it_answers() {
    let (mut d, r) = setup();
    open(&mut d, &r, 1, ViewDef::new(R, SUB));
    assert_eq!(subscriptions(&d), vec![(SUB, "record 7".to_string())]);
    assert!(d.c.w.store.out.iter().any(|q| matches!(q, Request::Subscribe { sub: SUB, demand, .. } if demand.live && demand.window == (0..1) && !demand.keys_only && demand.fields.contains(&field("assignees")))));
    assert_eq!(status(&d), "Loading Record…");
    assert!(
        d.find(Role::TextInput, "Title").is_none(),
        "no editors before the first answer"
    );
}

#[test]
fn the_card_shows_the_title_the_identity_row_and_the_filled_properties() {
    let (d, _r) = shown();
    assert_eq!(status(&d), "");
    assert_eq!(
        field_text(&d, Role::TextInput, "Title").as_deref(),
        Some("Buy milk")
    );
    assert_eq!(
        field_text(&d, Role::TextInput, "Slug").as_deref(),
        Some("buy-milk")
    );
    assert_eq!(
        field_text(&d, Role::TextInput, "Quantity").as_deref(),
        Some("-1")
    );
    assert_eq!(
        field_text(&d, Role::TextInput, "Due").as_deref(),
        Some("2026-11-30")
    );
    assert_eq!(
        field_text(&d, Role::TextInput, "Start").as_deref(),
        Some("")
    );
    assert!(d.find(Role::TextInput, "Estimate (minutes)").is_none());
    assert!(d.find(Role::Label, "Planning").is_none());
    assert!(d.find(Role::Label, "Record actions").is_some());
}

#[test]
fn a_quantity_of_zero_and_blank_text_count_as_empty() {
    let (mut d, r) = setup();
    open(&mut d, &r, 1, ViewDef::new(R, SUB));
    snapshot(
        &mut d,
        SUB,
        1,
        vec![row(
            R,
            &[
                ("head", text("A note")),
                ("quantity", Value::Int(0)),
                ("slug", text("   ")),
            ],
        )],
    );
    d.pump();
    assert_eq!(
        field_text(&d, Role::TextInput, "Quantity").as_deref(),
        Some("0")
    );
    assert_eq!(
        field_text(&d, Role::TextInput, "Slug").as_deref(),
        Some("   ")
    );
    assert!(
        d.find(Role::Button, "Show properties").is_some(),
        "the disclosure shows while a property is empty"
    );
}

#[test]
fn the_accordion_shows_every_property_in_its_group_and_says_whether_it_is_open() {
    let (mut d, _r) = shown();
    let b = d
        .find(Role::Button, "Show properties")
        .expect("the disclosure");
    let [_, _, width, height] = d.node_rect(b).unwrap();
    assert!(width >= 24.0 && height >= 24.0, "{width} × {height}");
    assert_eq!(
        d.c.w.rows.semantics.get(&b).and_then(|s| s.expanded),
        Some(false)
    );
    d.click(Role::Button, "Show properties").unwrap();
    for g in ["Identity and description", "Planning"] {
        assert!(d.find(Role::Label, g).is_some(), "{g}");
    }
    assert!(
        d.find(Role::Label, "Work").is_none(),
        "no work parts hosted: no Work group"
    );
    assert_eq!(
        field_text(&d, Role::TextInput, "Estimate (minutes)").as_deref(),
        Some("")
    );
    assert_eq!(
        field_text(&d, Role::TextInput, "Slug").as_deref(),
        Some("buy-milk"),
        "filled properties move into their groups"
    );
    let b = d
        .find(Role::Button, "Hide properties")
        .expect("the disclosure says what it does");
    assert_eq!(
        d.c.w.rows.semantics.get(&b).and_then(|s| s.expanded),
        Some(true)
    );
    d.click(Role::Button, "Hide properties").unwrap();
    assert!(d.find(Role::Label, "Planning").is_none());
    assert!(d.find(Role::TextInput, "Estimate (minutes)").is_none());
}

#[test]
fn title_only_shows_only_the_title_and_each_record_keeps_its_choice() {
    let (mut d, r) = shown();
    d.click(Role::Button, "Title only").unwrap();
    assert!(d.find(Role::TextInput, "Slug").is_none());
    assert!(d.find(Role::Label, "Record actions").is_none());
    assert_eq!(
        field_text(&d, Role::TextInput, "Title").as_deref(),
        Some("Buy milk")
    );
    assert_eq!(
        r.views().snapshot(&d.c.w),
        vec![(R, true, false)],
        "saved per Record"
    );
    assert_eq!(
        (r.views().saved(&d.c.w, R), r.views().saved(&d.c.w, 8)),
        ((true, false), (false, false)),
        "what each Record's views save"
    );
    open(&mut d, &r, 2, ViewDef::new(R, SUB + 1));
    open(&mut d, &r, 3, ViewDef::new(8, SUB + 2));
    snapshot(&mut d, SUB + 1, 1, vec![milk()]);
    snapshot(
        &mut d,
        SUB + 2,
        1,
        vec![row(
            8,
            &[
                ("head", text("Call the plumber")),
                ("slug", text("plumber")),
            ],
        )],
    );
    d.pump();
    assert_eq!(
        field_text(&d, Role::TextInput, "Slug").as_deref(),
        Some("plumber"),
        "only the other Record shows its slug"
    );
    let title =
        d.c.w
            .rows
            .semantics
            .iter()
            .find(|(n, s)| {
                s.role == Role::TextInput
                    && s.name.as_deref() == Some("Title")
                    && d.c.w.rows.item[**n as usize] == 1
            })
            .map(|(n, _)| *n)
            .unwrap();
    let rect = d.node_rect(title).unwrap();
    d.hover(Some([rect[0] + 4.0, rect[1] + 4.0]));
    d.pump();
    assert!(
        d.find(Role::Button, "Show filled properties").is_none(),
        "only the disclosure while only the title shows"
    );
    d.click(Role::Button, "Show properties").unwrap();
    d.click(Role::Button, "Show filled properties").unwrap();
    assert_eq!(r.views().snapshot(&d.c.w), Vec::<(u64, bool, bool)>::new());
}

#[test]
fn a_property_change_shows_at_once_and_leaves_as_one_edit() {
    let (mut d, _r) = shown();
    let slug = d.find(Role::TextInput, "Slug").unwrap();
    d.w().set_field_text(slug, "  milk-2  ");
    d.pump();
    let m = mutations(&d);
    assert_eq!(m.len(), 1, "{m:?}");
    assert_eq!(
        (m[0].1, m[0].2.as_str(), m[0].3.clone()),
        (R, "slug", text("milk-2")),
        "saved trimmed"
    );
    assert_eq!(
        d.c.w.store.peek(R, field("slug")),
        text("milk-2"),
        "shown at once in every view"
    );
    receipt(&mut d, 2, m[0].0, None);
    d.pump();
    assert_eq!(
        mutations(&d).len(),
        1,
        "an accepted change sends nothing more"
    );
}

#[test]
fn text_typed_while_a_change_waits_follows_when_it_is_answered() {
    let (mut d, _r) = shown();
    let slug = d.find(Role::TextInput, "Slug").unwrap();
    d.w().set_field_text(slug, "a");
    d.pump();
    d.w().set_field_text(slug, "ab");
    d.pump();
    let m = mutations(&d);
    assert_eq!(m.len(), 1, "one change of a field at a time");
    receipt(&mut d, 2, m[0].0, None);
    d.pump();
    let m = mutations(&d);
    assert_eq!(m.len(), 2);
    assert_eq!(m[1].3, text("ab"), "the latest text followed");
}

#[test]
fn a_refusal_brings_the_records_value_back_with_its_reason() {
    let (mut d, _r) = shown();
    let q = d.find(Role::TextInput, "Quantity").unwrap();
    d.w().set_field_text(q, "lots");
    d.pump();
    let m = mutations(&d);
    assert_eq!(
        m.last().map(|m| m.3.clone()),
        Some(text("lots")),
        "saved as typed: the backend checks it"
    );
    receipt(&mut d, 2, m[0].0, Some("Enter an exact decimal quantity"));
    d.pump();
    assert_eq!(
        d.c.w.store.peek(R, field("quantity")),
        Value::Int(-1),
        "the edit was taken back"
    );
    assert_eq!(
        field_text(&d, Role::TextInput, "Quantity").as_deref(),
        Some("-1")
    );
    assert_eq!(
        label_text(&d, "Quantity message").as_deref(),
        Some("Enter an exact decimal quantity")
    );
    assert_eq!(mutations(&d).len(), 1, "a refused value is not sent again");
}

#[test]
fn ctrl_z_undoes_a_one_line_propertys_text_as_a_change_and_a_refused_undo_keeps_its_step() {
    let (mut d, _r) = shown();
    let (undo, redo) = (Mods(Mods::CTRL), Mods(Mods::CTRL | Mods::SHIFT));
    let slug = d.find(Role::TextInput, "Slug").unwrap();
    d.focus = Some(1);
    d.w().set_focus(Some(slug));
    d.press(keysym::END);
    d.type_keys("x");
    d.pump();
    let m = mutations(&d);
    assert_eq!(m.last().map(|m| m.3.clone()), Some(text("buy-milkx")));
    d.press_key(keysym::LOWER_Z, undo);
    d.pump();
    assert_eq!(
        field_text(&d, Role::TextInput, "Slug").as_deref(),
        Some("buy-milkx"),
        "held while its change waits"
    );
    receipt(&mut d, 2, m[0].0, None);
    d.pump();
    d.press_key(keysym::LOWER_Z, undo);
    d.pump();
    assert_eq!(
        field_text(&d, Role::TextInput, "Slug").as_deref(),
        Some("buy-milk")
    );
    let m = mutations(&d);
    assert_eq!(
        (m.len(), m[1].3.clone()),
        (2, text("buy-milk")),
        "the undone text is saved"
    );
    receipt(&mut d, 3, m[1].0, Some("This slug is taken"));
    d.pump();
    assert_eq!(
        field_text(&d, Role::TextInput, "Slug").as_deref(),
        Some("buy-milkx")
    );
    assert_eq!(
        label_text(&d, "Slug message").as_deref(),
        Some("This slug is taken")
    );
    d.press_key(keysym::LOWER_Z, undo);
    d.pump();
    assert_eq!(
        field_text(&d, Role::TextInput, "Slug").as_deref(),
        Some("buy-milk"),
        "the refused undo kept its step"
    );
    let m = mutations(&d);
    assert_eq!((m.len(), m[2].3.clone()), (3, text("buy-milk")));
    receipt(&mut d, 4, m[2].0, None);
    d.pump();
    d.press_key(keysym::UPPER_Z, redo);
    d.pump();
    assert_eq!(
        field_text(&d, Role::TextInput, "Slug").as_deref(),
        Some("buy-milkx")
    );
    assert_eq!(
        mutations(&d).last().map(|m| m.3.clone()),
        Some(text("buy-milkx"))
    );
}

#[test]
fn the_estimate_must_be_a_finite_number_and_emptying_it_clears_it() {
    let (mut d, _r) = shown();
    d.click(Role::Button, "Show properties").unwrap();
    let e = d.find(Role::TextInput, "Estimate (minutes)").unwrap();
    d.w().set_field_text(e, "soon");
    d.pump();
    assert_eq!(
        label_text(&d, "Estimate (minutes) message").as_deref(),
        Some("Estimate must be a number")
    );
    d.w().set_field_text(e, "inf");
    d.pump();
    assert_eq!(
        label_text(&d, "Estimate (minutes) message").as_deref(),
        Some("Estimate must be finite")
    );
    assert!(mutations(&d).is_empty(), "nothing invalid is sent");
    d.w().set_field_text(e, "45");
    d.pump();
    assert_eq!(
        label_text(&d, "Estimate (minutes) message").as_deref(),
        Some("")
    );
    let m = mutations(&d);
    assert_eq!(
        (m[0].2.as_str(), m[0].3.clone()),
        ("estimate_min", Value::Int(45))
    );
    receipt(&mut d, 2, m[0].0, None);
    d.pump();
    d.w().set_field_text(e, "");
    d.pump();
    assert_eq!(
        mutations(&d).last().map(|m| m.3.clone()),
        Some(Value::None),
        "emptied: cleared"
    );
}

#[test]
fn a_date_is_saved_as_a_day_and_anything_else_is_left_to_the_backend() {
    let (mut d, _r) = shown();
    let s = d.find(Role::TextInput, "Start").unwrap();
    d.w().set_field_text(s, "2026-11-28");
    d.pump();
    assert_eq!(mutations(&d)[0].3, Value::Date(20_785));
    let first = mutations(&d)[0].0;
    receipt(&mut d, 2, first, None);
    d.pump();
    d.w().set_field_text(s, "2026-11-28T09:00:00-03:00");
    d.pump();
    assert_eq!(mutations(&d)[1].3, text("2026-11-28T09:00:00-03:00"));
}

#[test]
fn an_edit_elsewhere_reaches_the_view_unless_its_field_holds_unsent_text() {
    let (mut d, _r) = shown();
    patch(&mut d, SUB, 1, 1, R, "slug", text("whole-milk"));
    d.pump();
    assert_eq!(
        field_text(&d, Role::TextInput, "Slug").as_deref(),
        Some("whole-milk")
    );
    d.click(Role::Button, "Show properties").unwrap();
    let e = d.find(Role::TextInput, "Estimate (minutes)").unwrap();
    d.w().set_field_text(e, "1h");
    d.pump();
    patch(&mut d, SUB, 2, 1, R, "estimate_min", Value::Int(30));
    d.pump();
    assert_eq!(
        field_text(&d, Role::TextInput, "Estimate (minutes)").as_deref(),
        Some("1h")
    );
}

#[test]
fn a_missing_record_hides_the_card_keeps_its_drafts_and_offers_a_refresh() {
    let (mut d, _r) = shown();
    ops(&mut d, SUB, 1, 2, 0, vec![ListOp::Remove { at: 0 }]);
    d.pump();
    assert_eq!(
        status(&d),
        "Record unavailable. It may have been deleted or access may have changed. Your draft is kept."
    );
    let title = d
        .find(Role::TextInput, "Title")
        .expect("the card is kept, hidden");
    assert!(!d.visible(title), "hidden while the Record is unavailable");
    d.click(Role::Button, "Refresh Record").unwrap();
    assert_eq!(status(&d), "Loading Record…");
    assert!(
        d.find(Role::Button, "Refresh Record").is_none(),
        "hidden while refreshing"
    );
    assert_eq!(
        subscriptions(&d).iter().filter(|(s, _)| *s == SUB).count(),
        2,
        "asked again"
    );
    snapshot(&mut d, SUB, 3, vec![milk()]);
    d.pump();
    assert_eq!(status(&d), "");
    let title = d.find(Role::TextInput, "Title").unwrap();
    assert!(d.visible(title), "it comes back with the Record");
}

#[test]
fn a_closed_query_shows_its_reason_and_another_record_is_refused() {
    let (mut d, r) = setup();
    open(&mut d, &r, 1, ViewDef::new(R, SUB));
    closed(&mut d, 1, SUB, "Permission denied");
    d.pump();
    assert_eq!(status(&d), "Permission denied.");
    assert!(d.find(Role::Button, "Refresh Record").is_some());
    open(&mut d, &r, 2, ViewDef::new(R, SUB + 1));
    snapshot(
        &mut d,
        SUB + 1,
        1,
        vec![row(9, &[("head", text("Someone else"))])],
    );
    d.pump();
    assert!(d.find(Role::Label, "status").is_some());
    let texts: Vec<String> =
        d.c.w
            .rows
            .semantics
            .iter()
            .filter(|(_, s)| s.role == Role::Label && s.name.as_deref() == Some("status"))
            .filter_map(|(n, _)| d.c.w.text_of(*n).map(|t| t.to_string()))
            .collect();
    assert!(
        texts.iter().any(|t| t == "Invalid Record rows"),
        "{texts:?}"
    );
}

#[test]
fn the_description_opens_rendered_and_its_modes_switch_without_losing_the_text() {
    let (mut d, _r) = shown();
    let pretty = d.find(Role::Tab, "Pretty").expect("the modes");
    assert_eq!(
        d.c.w.rows.semantics.get(&pretty).and_then(|s| s.selected),
        Some(true),
        "it opens rendered"
    );
    assert!(
        d.find(Role::Label, "Shopping").is_some(),
        "the heading is rendered"
    );
    assert!(d.find(Role::TextInput, "Description").is_none());
    d.click(Role::Tab, "Raw").unwrap();
    assert_eq!(
        field_text(&d, Role::TextInput, "Description").as_deref(),
        Some("# Shopping\n\nTwo litres.")
    );
    assert!(
        d.find(Role::Label, "Shopping").is_none(),
        "Raw shows only the editor"
    );
    d.click(Role::Tab, "Side by side").unwrap();
    assert!(d.find(Role::TextInput, "Description").is_some());
    assert!(d.find(Role::Label, "Shopping").is_some());
    let raw = d.find(Role::Tab, "Raw").unwrap();
    assert_eq!(
        d.c.w.rows.semantics.get(&raw).and_then(|s| s.selected),
        Some(false)
    );
}

#[test]
fn typing_in_the_editor_shows_in_the_rendered_body_in_the_same_turn() {
    let (mut d, _r) = shown();
    d.click(Role::Tab, "Side by side").unwrap();
    d.pump();
    let editor = d.find(Role::TextInput, "Description").expect("the editor");
    let heading = d
        .find(Role::Label, "Shopping")
        .expect("the rendered heading");
    d.focus = Some(1);
    d.w().set_focus(Some(editor));
    d.type_keys("x");
    d.pump();
    let typed = d.c.w.field_text(editor).unwrap_or_default().to_string();
    assert!(typed.contains('x'), "the editor took the key: {typed:?}");
    assert_eq!(
        d.c.w.store.peek(R, field("body")),
        text(&typed),
        "the Record's cell follows the session"
    );
    let rendered: Vec<String> =
        d.c.w
            .rows
            .semantics
            .iter()
            .filter(|(_, s)| s.role == Role::Label)
            .filter_map(|(n, _)| d.c.w.text_of(*n).map(|t| t.to_string()))
            .collect();
    assert!(
        rendered.iter().any(|t| t.contains('x')),
        "the rendered body shows the typed character: {rendered:?}"
    );
    assert_eq!(
        d.c.w.jobs.stats.started, 0,
        "a short body is cut here and now"
    );
    let _ = heading;
}

#[test]
fn an_edit_of_the_body_rebuilds_only_the_blocks_it_changed() {
    let (mut d, _r) = shown();
    let heading = d.find(Role::Label, "Shopping").unwrap();
    patch(
        &mut d,
        SUB,
        1,
        1,
        R,
        "body",
        text("# Shopping\n\nThree litres."),
    );
    d.pump();
    assert_eq!(
        d.find(Role::Label, "Shopping"),
        Some(heading),
        "the unchanged heading kept its row"
    );
    assert!(
        d.c.w
            .rows
            .semantics
            .iter()
            .any(|(n, s)| s.role == Role::Label
                && d.c.w.text_of(*n).as_deref() == Some("Three litres.")),
        "the changed paragraph is shown"
    );
}

#[test]
fn a_small_edit_of_a_long_body_is_cut_again_in_the_same_turn_around_its_change() {
    let (mut d, r) = setup();
    open(&mut d, &r, 1, ViewDef::new(R, SUB));
    let para = |i: usize| format!("Paragraph {i} of a body long enough to be cut on a worker.");
    let long: String = (0..120).map(|i| format!("{}\n\n", para(i))).collect();
    assert!(long.len() > lince_content::markdown::INLINE_PARSE_BYTES);
    snapshot(
        &mut d,
        SUB,
        1,
        vec![row(R, &[("head", text("Buy milk")), ("body", text(&long))])],
    );
    let label = |d: &StageDouble, t: &str| {
        d.c.w
            .rows
            .semantics
            .iter()
            .find(|(n, s)| s.role == Role::Label && d.c.w.text_of(**n).as_deref() == Some(t))
            .map(|(n, _)| *n)
    };
    for _ in 0..2_000 {
        d.pump();
        if label(&d, &para(0)).is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert!(
        label(&d, &para(0)).is_some(),
        "the first cut landed from the worker"
    );
    assert_eq!(d.c.w.jobs.stats.started, 1, "one job: the first cut");
    let second = label(&d, &para(1)).expect("the second paragraph shows");
    let edited = long.replacen("Paragraph 0 of", "Paragraph zero of", 1);
    patch(&mut d, SUB, 1, 1, R, "body", text(&edited));
    d.pump();
    assert!(
        label(
            &d,
            "Paragraph zero of a body long enough to be cut on a worker."
        )
        .is_some(),
        "the edit shows"
    );
    assert_eq!(
        label(&d, &para(1)),
        Some(second),
        "its neighbour kept its row"
    );
    assert_eq!(
        d.c.w.jobs.stats.started, 1,
        "a small edit is cut again here and now: no job"
    );
    let replaced: String = (0..120)
        .map(|i| format!("Another paragraph, number {i}, replacing the body.\n\n"))
        .collect();
    patch(&mut d, SUB, 2, 1, R, "body", text(&replaced));
    d.pump();
    assert_eq!(
        d.c.w.jobs.stats.started, 2,
        "a large change is cut on the worker"
    );
    assert!(label(&d, "Another paragraph, number 0, replacing the body.").is_some());
}

#[test]
fn parts_of_other_components_show_where_the_program_installed_them() {
    let (mut d, r) = setup();
    fn mark(w: &mut World, parent: lince_content::rows::NodeIdx, name: &str) {
        let n = w.label(
            parent,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            lince_records::kit::text(12.0, 0),
            name,
        );
        w.semantics(
            n,
            lince_content::rows::Semantics {
                role: Role::Label,
                name: Some(name.into()),
                ..Default::default()
            },
        );
    }
    type Part = Rc<dyn Fn(&mut World, lince_content::rows::NodeIdx, u64)>;
    let part = |name: &'static str| -> Part {
        Rc::new(move |w: &mut World, parent, _record| mark(w, parent, name))
    };
    let editable: Rc<RefCell<Vec<bool>>> = Rc::default();
    let e2 = editable.clone();
    d.w().set_ext(Rc::new(AssertionEditor(Rc::new(
        move |w: &mut World, parent, _record, edit| {
            e2.borrow_mut().push(edit);
            mark(w, parent, "Hosted assertions");
        },
    ))));
    d.w().set_ext(Rc::new(DatePicker(Rc::new(
        |w: &mut World, parent, _record, due| {
            mark(w, parent, if due { "Due picker" } else { "Start picker" })
        },
    ))));
    d.w().set_ext(Rc::new(Threads(part("Hosted threads"))));
    d.w().set_ext(Rc::new(WorkTimer(part("Hosted timer"))));
    d.w().set_ext(Rc::new(WorkLogs(part("Hosted logs"))));
    open(&mut d, &r, 1, ViewDef::new(R, SUB));
    let assertions =
        r#"[{"uid":"a1","predicate":"needs","object":"r_dairy","resolved_object":"Dairy"}]"#;
    let logs = r#"[{"id":"work.log:1","start":"2026-11-27T09:00:00-03:00","end":null}]"#;
    snapshot(
        &mut d,
        SUB,
        1,
        vec![row(
            R,
            &[
                ("head", text("Buy milk")),
                ("assertions", text(assertions)),
                ("work_logs", text(logs)),
                ("start_date", Value::Date(20_785)),
            ],
        )],
    );
    d.pump();
    for name in [
        "Hosted assertions",
        "Hosted threads",
        "Hosted timer",
        "Hosted logs",
        "Start picker",
        "Due picker",
    ] {
        assert!(d.find(Role::Label, name).is_some(), "{name}");
    }
    assert_eq!(
        *editable.borrow(),
        [true],
        "the full view's assertions are editable"
    );
    let (mut d, r) = setup();
    open(&mut d, &r, 1, ViewDef::new(R, SUB));
    snapshot(
        &mut d,
        SUB,
        1,
        vec![row(
            R,
            &[("head", text("Buy milk")), ("assertions", text(assertions))],
        )],
    );
    d.pump();
    assert_eq!(
        label_text(&d, "Assertions").as_deref(),
        Some("#needs → Dairy")
    );
    assert!(d.find(Role::Label, "Hosted threads").is_none());
}

#[test]
fn the_records_actions_send_named_events() {
    let (mut d, _r) = shown();
    let heard: Rc<RefCell<Vec<(String, u64)>>> = Rc::default();
    for name in [
        lince_records::view::OPEN_RECORD,
        lince_records::view::EDIT_EXTENSIONS,
    ] {
        let h = heard.clone();
        let ev = d.w().rt.event_name(name);
        let root = d.w().rt.root();
        d.w().within(root, |w| {
            w.listen(ev, move |_w, msg| {
                if let Some(r) = msg.payload.downcast_ref::<u64>() {
                    h.borrow_mut().push((name.to_string(), *r));
                }
            });
        });
    }
    d.click(Role::Button, "Edit Record data…").unwrap();
    d.click(Role::Button, "Extensions…").unwrap();
    d.pump();
    assert_eq!(
        *heard.borrow(),
        vec![
            ("open-record".to_string(), R),
            ("edit-extensions".to_string(), R)
        ]
    );
    assert!(
        d.find(Role::Button, "Delete this Record").is_none(),
        "not offered without the setting"
    );
}

#[test]
fn delete_this_record_deletes_at_once_and_a_refusal_shows_in_the_message_line() {
    let (mut d, r) = setup();
    open(
        &mut d,
        &r,
        1,
        ViewDef {
            delete: true,
            ..ViewDef::new(R, SUB)
        },
    );
    snapshot(&mut d, SUB, 1, vec![milk()]);
    d.pump();
    d.click(Role::Button, "Delete this Record").unwrap();
    let id =
        d.c.w
            .store
            .out
            .iter()
            .find_map(|q| {
                if let Request::Delete { id, record: R } = q {
                    Some(*id)
                } else {
                    None
                }
            })
            .expect("deleted at once, without asking");
    receipt(&mut d, 2, id, Some("Your role cannot delete this Record"));
    d.pump();
    assert_eq!(status(&d), "Your role cannot delete this Record");
}

#[test]
fn the_three_arrangements() {
    let (mut d, r) = setup();
    open(
        &mut d,
        &r,
        1,
        ViewDef {
            arrangement: Arrangement::Description,
            ..ViewDef::new(R, SUB)
        },
    );
    snapshot(&mut d, SUB, 1, vec![milk()]);
    d.pump();
    assert!(d.find(Role::TextInput, "Title").is_some());
    assert!(d.find(Role::Tab, "Pretty").is_some(), "the description");
    assert!(
        d.find(Role::TextInput, "Slug").is_none(),
        "only the title and the description"
    );
    let (mut d, r) = setup();
    open(
        &mut d,
        &r,
        1,
        ViewDef {
            arrangement: Arrangement::Call,
            ..ViewDef::new(R, SUB)
        },
    );
    snapshot(&mut d, SUB, 1, vec![milk()]);
    d.pump();
    assert!(
        d.find(Role::Label, "Calls are not available here yet")
            .is_some()
    );
    assert!(d.find(Role::Tab, "Pretty").is_none());
}

#[test]
fn the_view_saves_its_settings_and_closing_it_ends_its_query() {
    let (mut d, r) = shown();
    let def = ViewDef::new(R, SUB);
    assert_eq!(r.settings(&d.c.w, 1), Some(Kind::RecordView(def)));
    r.close(d.w(), 1);
    d.pump();
    assert!(
        d.c.w
            .store
            .out
            .iter()
            .any(|q| matches!(q, Request::Unsubscribe { sub: SUB }))
    );
    assert_eq!(r.settings(&d.c.w, 1), None);
}

#[test]
fn a_field_change_runs_a_bounded_number_of_computations() {
    let (mut d, _r) = shown();
    let mut worst = 0;
    for k in 0..10u64 {
        patch(
            &mut d,
            SUB,
            1 + k,
            1,
            R,
            "head",
            text(&format!("Buy milk {k}")),
        );
        worst = worst.max(runs(&mut d));
    }
    assert!(worst <= 12, "{worst} computations for one title change");
}

#[test]
fn a_placed_card_taller_than_its_box_scrolls_within_it() {
    let (mut d, r) = setup();
    d.w().add_item(
        1,
        "Record",
        r.builder(Kind::RecordView(ViewDef::new(R, SUB))),
    );
    d.place(1, [0.0, 0.0], [520.0, 240.0], Lod::Live);
    d.pump();
    d.attach();
    snapshot(&mut d, SUB, 1, vec![milk()]);
    d.pump();
    let card = d.find(Role::Group, "Record").expect("the card");
    let viewport = d.c.w.rows.parent[card as usize];
    let vr = d.node_rect(viewport).expect("its scroll area");
    assert!(
        vr[3] <= 240.0,
        "the scroll area stays within the 240 px box: {vr:?}"
    );
    assert!(
        d.node_rect(card).unwrap()[3] > 240.0,
        "the card is taller than the box"
    );
    let actions = d.find(Role::Label, "Record actions").expect("the actions");
    let before = d.node_rect(actions).unwrap()[1];
    assert!(before > 240.0, "the actions start below the box");
    assert!(
        d.wheel([260.0, 120.0], 400.0),
        "the wheel over the card is caught"
    );
    d.pump();
    let after = d.node_rect(actions).unwrap()[1];
    assert!(
        after < before,
        "the wheel scrolls the card: {before} → {after}"
    );
}

#[test]
fn code_tools_are_opt_in_for_commands_and_preserve_description_modes() {
    for kind in ["plain", "command"] {
        let (mut d, r) = setup();
        let calls = Rc::new(std::cell::Cell::new(0));
        let observed = calls.clone();
        d.w()
            .set_ext(Rc::new(lince_component_hosts::CommandSource(Rc::new(
                move |w, parent, uid, _, raw| {
                    assert_eq!(uid, R);
                    observed.set(observed.get() + 1);
                    raw(w, parent);
                },
            ))));
        open(&mut d, &r, 1, ViewDef::new(R, SUB));
        let mut source = milk();
        source.values.push((field("kind"), text(kind)));
        snapshot(&mut d, SUB, 1, vec![source]);
        d.pump();
        assert_eq!(calls.get(), 0);
        for mode in ["Raw", "Side by side", "Pretty"] {
            d.click(Role::Tab, mode).unwrap();
            d.pump();
            let input = field_text(&d, Role::TextInput, "Description");
            assert_eq!(
                input.as_deref(),
                (mode != "Pretty").then_some("# Shopping\n\nTwo litres.")
            );
            assert_eq!(d.find(Role::Label, "Shopping").is_some(), mode != "Raw");
        }
        assert_eq!(calls.get() > 0, kind == "command");
    }
}
