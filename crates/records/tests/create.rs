mod common;

use common::*;
use lince_content::bus::{Body, Envelope, MutationOk, Receipt, Request};
use lince_content::harness::StageDouble;
use lince_content::rows::Role;
use lince_content::text::keys::keysym;
use lince_content::vocab::Lod;
use lince_records::actions::RecordAction;
use lince_records::create::{self, CastleDef};
use lince_records::queries::{self, RecordQuery};
use lince_records::{Kind, Records};
use std::sync::Arc;

const CASTLE: u32 = 1;
const VIEW_SUB: u32 = 40;
const FIND: u32 = 41;
const MILK: u64 = 7;
const BREAD: u64 = 8;

fn pump(d: &mut StageDouble) {
    pump_popups(d, CASTLE);
    d.focus = Some(CASTLE);
}

fn opened() -> (StageDouble, Records) {
    opened_with(None)
}

fn opened_with(record: Option<u64>) -> (StageDouble, Records) {
    let (mut d, r) = setup();
    d.w().add_item(
        CASTLE,
        "Record Castle",
        r.builder(Kind::Castle(CastleDef {
            record,
            sub: VIEW_SUB,
            find: FIND,
            mode: Default::default(),
        })),
    );
    d.place(CASTLE, [0.0, 0.0], create::SIZE, Lod::Live);
    d.focus = Some(CASTLE);
    pump(&mut d);
    d.attach();
    (d, r)
}

fn matched() -> (StageDouble, Records) {
    let (mut d, r) = opened();
    snapshot(
        &mut d,
        FIND,
        1,
        vec![
            row(MILK, &[("head", text("Buy milk")), ("slug", text("milk"))]),
            row(BREAD, &[("head", text("Buy bread"))]),
        ],
    );
    pump(&mut d);
    (d, r)
}

fn finds(d: &StageDouble) -> Vec<Vec<(String, String)>> {
    subscriptions(d)
        .into_iter()
        .filter(|(s, _)| *s == FIND)
        .filter_map(|(_, q)| match queries::parse(&q) {
            Some(RecordQuery::Find { conditions, .. }) => Some(
                conditions
                    .iter()
                    .map(|(f, t)| (f.to_string(), t.to_string()))
                    .collect(),
            ),
            _ => None,
        })
        .collect()
}

fn actions(d: &StageDouble) -> Vec<(u64, RecordAction)> {
    d.c.w
        .store
        .out
        .iter()
        .filter_map(|r| {
            if let Request::Action { id, action, .. } = r {
                RecordAction::parse(action).map(|a| (*id, a))
            } else {
                None
            }
        })
        .collect()
}

fn status(d: &StageDouble) -> String {
    label_text(d, "status").unwrap_or_default()
}

fn focused(d: &StageDouble) -> Option<u32> {
    d.c.w.focus.map(|f| f.1)
}

fn created(d: &mut StageDouble, stamp: u64, id: u64, record: u64) {
    d.c.bus.push_back(Envelope {
        stamp,
        body: Body::Receipt(Receipt::Mutation {
            id,
            result: Ok(MutationOk {
                record_rev: stamp,
                warnings: Vec::new(),
                created: Some(record),
            }),
        }),
    });
}

fn pair(f: &str, t: &str) -> (String, String) {
    (f.to_string(), t.to_string())
}

#[test]
fn initial_matches_are_laid_out_below_the_title_before_the_first_press() {
    let (d, _r) = matched();
    let title = d.find(Role::TextInput, "Title").unwrap();
    let list = d.find(Role::List, "Matches").unwrap();
    let [_, top, _, height] = d.node_rect(title).unwrap();
    let [_, menu_top, _, _] = d.node_rect(list).unwrap();
    assert!(
        menu_top >= top + height,
        "Matches at {menu_top} overlaps Title at {top} + {height}"
    );
}

#[test]
fn the_form_opens_on_title_and_every_field_narrows_one_query() {
    let (mut d, _r) = opened();
    assert!(d.find(Role::Label, create::HEADING).is_some());
    assert_eq!(status(&d), create::READY);
    for i in create::Input::ALL {
        assert!(
            d.find(Role::TextInput, i.label()).is_some(),
            "{} is named",
            i.label()
        );
    }
    assert_eq!(
        focused(&d),
        d.find(Role::TextInput, "Title"),
        "the keyboard is in Title"
    );
    assert_eq!(
        finds(&d),
        vec![Vec::<(String, String)>::new()],
        "with every field blank, every Record matches"
    );
    assert!(d.c.w.store.out.iter().any(|q| matches!(q, Request::Subscribe { sub, demand, .. } if *sub == FIND && demand.window == (0..queries::FIND))), "at most 100 at once");
    d.text("Milk");
    pump(&mut d);
    assert_eq!(finds(&d).last(), Some(&vec![pair("head", "milk")]));
    let sent = finds(&d).len();
    d.text("  ");
    pump(&mut d);
    assert_eq!(finds(&d).len(), sent, "trailing spaces change no condition");
    d.press(keysym::TAB);
    pump(&mut d);
    assert_eq!(focused(&d), d.find(Role::TextInput, "Slug"));
    assert!(
        d.find(Role::List, "Matches").is_some(),
        "the matches follow the keyboard to Slug"
    );
    d.text("Buy");
    pump(&mut d);
    assert_eq!(
        finds(&d).last(),
        Some(&vec![pair("head", "milk"), pair("slug", "buy")])
    );
    d.press(keysym::ESCAPE);
    pump(&mut d);
    d.click(Role::TextInput, "Estimate (minutes)").unwrap();
    d.focus = Some(CASTLE);
    d.text("30");
    pump(&mut d);
    assert_eq!(
        finds(&d).last(),
        Some(&vec![
            pair("head", "milk"),
            pair("slug", "buy"),
            pair("estimate_min", "30")
        ]),
        "every field narrows, whichever is typed in"
    );
}

#[test]
fn matches_show_under_title_and_enter_opens_the_highlighted_one_in_place() {
    let (mut d, _r) = matched();
    assert!(
        d.find(Role::List, "Matches").is_some(),
        "shown while Title has the keyboard"
    );
    assert!(d.find(Role::Button, "Buy milk  @milk").is_some());
    assert!(d.find(Role::Button, "Buy bread").is_some());
    assert_eq!(
        focused(&d),
        d.find(Role::TextInput, "Title"),
        "the matches never take the keyboard"
    );
    d.press(keysym::DOWN);
    pump(&mut d);
    d.press(keysym::DOWN);
    pump(&mut d);
    d.press(keysym::RETURN);
    pump(&mut d);
    assert!(
        d.find(Role::Label, create::HEADING).is_none(),
        "the form went"
    );
    assert!(d.find(Role::List, "Matches").is_none());
    assert!(
        subscriptions(&d)
            .iter()
            .any(|(s, q)| *s == VIEW_SUB && q == &format!("record {BREAD}")),
        "the castle shows Buy bread's full view"
    );
    assert!(
        d.c.w
            .store
            .out
            .iter()
            .any(|q| matches!(q, Request::Unsubscribe { sub } if *sub == FIND)),
        "the matches' query ends"
    );
    assert!(actions(&d).is_empty(), "nothing is created or changed");
}

#[test]
fn escape_hides_the_matches_until_the_conditions_change() {
    let (mut d, _r) = matched();
    d.press(keysym::ESCAPE);
    pump(&mut d);
    assert!(d.find(Role::List, "Matches").is_none(), "hidden");
    assert!(
        d.find(Role::Label, create::HEADING).is_some(),
        "the form stays"
    );
    d.press(keysym::ESCAPE);
    pump(&mut d);
    assert!(d.find(Role::Label, create::HEADING).is_some());
    d.text("b");
    pump(&mut d);
    assert!(
        d.find(Role::List, "Matches").is_some(),
        "a change to the conditions shows them again"
    );
    d.press(keysym::ESCAPE);
    pump(&mut d);
    d.press(keysym::DOWN);
    pump(&mut d);
    assert!(
        d.find(Role::List, "Matches").is_some(),
        "Down shows them again"
    );
}

#[test]
fn a_press_on_a_match_opens_it() {
    let (mut d, _r) = matched();
    d.click(Role::Button, "Buy milk  @milk").unwrap();
    pump(&mut d);
    assert!(
        subscriptions(&d)
            .iter()
            .any(|(s, q)| *s == VIEW_SUB && q == &format!("record {MILK}"))
    );
    assert!(d.find(Role::Label, create::HEADING).is_none());
}

#[test]
fn typing_a_slug_selects_the_first_current_match_and_never_opens_a_stale_one() {
    let (mut d, r) = matched();
    d.press(keysym::TAB);
    pump(&mut d);
    d.press(keysym::DOWN);
    d.text("mi");
    pump(&mut d);
    assert_eq!(finds(&d).last(), Some(&vec![pair("slug", "mi")]));
    assert!(d.find(Role::Button, "Buy milk  @milk").is_some());
    assert_eq!(label_text(&d, "Matches status").as_deref(), Some(create::LOADING));
    d.press(keysym::RETURN);
    pump(&mut d);
    assert!(r.views().def(CASTLE).is_none());
    snapshot(
        &mut d,
        FIND,
        2,
        vec![
            row(MILK, &[("head", text("Buy milk")), ("slug", text("milk"))]),
            row(
                BREAD,
                &[("head", text("Milk bread")), ("slug", text("milk-bread"))],
            ),
        ],
    );
    pump(&mut d);
    d.press(keysym::RETURN);
    pump(&mut d);
    assert_eq!(r.views().def(CASTLE).unwrap().record, MILK);
    assert!(actions(&d).is_empty());
}

#[test]
fn a_changed_slug_searches_without_renaming_the_loaded_record_and_cancel_restores_it() {
    let (mut d, r) = opened_with(Some(MILK));
    snapshot(
        &mut d,
        VIEW_SUB,
        1,
        vec![row(MILK, &[("head", text("Milk")), ("slug", text("milk"))])],
    );
    pump(&mut d);
    let slug = d.find(Role::TextInput, "Slug").unwrap();
    d.w().set_focus(Some(slug));
    d.text("-shake");
    pump(&mut d);
    assert!(mutations(&d).is_empty());
    assert_eq!(finds(&d).last(), Some(&vec![pair("slug", "milk-shake")]));
    assert_eq!(focused(&d), d.find(Role::TextInput, "Slug"));
    assert_eq!(field_text(&d, Role::TextInput, "Title").as_deref(), Some(""));
    assert!(matches!(
        r.settings(d.w(), CASTLE),
        Some(Kind::Castle(CastleDef { record: None, .. }))
    ));
    assert!(r.views().def(CASTLE).is_none());
    snapshot(&mut d, FIND, 2, vec![]);
    pump(&mut d);
    d.press(keysym::RETURN);
    pump(&mut d);
    assert!(actions(&d).is_empty());
    d.click(Role::Button, "Cancel").unwrap();
    pump(&mut d);
    assert_eq!(r.views().def(CASTLE).unwrap().record, MILK);
    assert!(mutations(&d).is_empty());
}

#[test]
fn new_record_clears_the_form_and_creates_a_distinct_record_each_time() {
    let (mut d, r) = opened();
    let mut previous = None;
    for (id, title) in [(MILK, "Milk"), (BREAD, "Bread")] {
        assert_eq!(focused(&d), d.find(Role::TextInput, "Title"));
        assert_eq!(field_text(&d, Role::TextInput, "Title").as_deref(), Some(""));
        d.text(title);
        pump(&mut d);
        d.click(Role::Button, "Create").unwrap();
        pump(&mut d);
        let (request, action) = actions(&d).pop().unwrap();
        let RecordAction::Create { identity, head, .. } = action else {
            panic!("expected a new Record")
        };
        assert_eq!(&*head, title);
        assert_ne!(previous.as_ref(), Some(&identity));
        previous = Some(identity);
        created(&mut d, id, request, id);
        pump(&mut d);
        assert_eq!(r.views().def(CASTLE).unwrap().record, id);
        d.click(Role::Button, create::NEW_RECORD).unwrap();
        pump(&mut d);
        assert!(r.views().def(CASTLE).is_none());
    }
    assert_eq!(actions(&d).len(), 2);
}

#[test]
fn a_match_keeps_the_field_focused_through_a_separate_press_and_release() {
    use lince_wire::{Mods, PointerKind, PointerSource, UiEvent, button};

    let (mut d, _r) = matched();
    let title = d.find(Role::TextInput, "Title").unwrap();
    for (seq, cancel) in [(1, true), (3, false)] {
        let milk = d.find(Role::Button, "Buy milk  @milk").unwrap();
        let [x, y, w, h] = d.node_rect(milk).unwrap();
        assert!(h >= 24.);
        let at = if cancel { y + 3. } else { y + h - 3. };
        let (item, node, bind_gen, local, flags) = d.hit([x + w / 2., at]).unwrap();
        assert_eq!(node.0, milk);
        assert_ne!(flags & lince_wire::hit_flags::KEEP_FOCUS, 0);
        assert_eq!(flags & lince_wire::hit_flags::FOCUSABLE, 0);
        let event = |seq, kind| UiEvent::Pointer {
            seq,
            source: PointerSource::Mouse,
            item,
            node,
            bind_gen,
            kind,
            local,
            mods: Mods(0),
            pen: None,
            time: 0,
        };
        d.send(event(seq, PointerKind::Press { button: button::LEFT, clicks: 1 }));
        pump(&mut d);
        assert_eq!(focused(&d), Some(title));
        assert_eq!(d.c.w.pressed, Some((item, milk)));
        assert!(subscriptions(&d).iter().all(|(s, _)| *s != VIEW_SUB));
        let end = if cancel {
            PointerKind::Cancel
        } else {
            PointerKind::Release { button: button::LEFT }
        };
        d.send(event(seq + 1, end));
        pump(&mut d);
        assert!(d.c.w.pressed.is_none());
        let opened = subscriptions(&d).iter().any(|(s, q)| {
            *s == VIEW_SUB && q == &format!("record {MILK}")
        });
        assert_eq!(opened, !cancel);
        assert_eq!(d.find(Role::List, "Matches").is_some(), cancel);
        if cancel {
            assert_eq!(focused(&d), Some(title));
            assert!(actions(&d).is_empty());
        }
    }
}

#[test]
fn the_query_says_what_it_holds() {
    let (mut d, _r) = opened();
    assert_eq!(
        label_text(&d, "Matches status").as_deref(),
        Some(create::LOADING)
    );
    snapshot(&mut d, FIND, 1, vec![]);
    pump(&mut d);
    assert_eq!(
        label_text(&d, "Matches status").as_deref(),
        Some(create::NO_MATCHES)
    );
    closed(&mut d, 2, FIND, "the query could not be read");
    pump(&mut d);
    assert_eq!(
        label_text(&d, "Matches status").as_deref(),
        Some("the query could not be read")
    );
}

#[test]
fn a_hosted_date_popup_writes_the_day_chosen_into_start_and_due() {
    use lince_records::host::DateChoice;
    use std::cell::RefCell;
    use std::rc::Rc;
    type Current = Rc<dyn Fn(&mut lince_content::world::World) -> Option<i32>>;
    type Chosen = Rc<dyn Fn(&mut lince_content::world::World, i32)>;
    let (mut d, r) = setup();
    let calls: Rc<RefCell<Vec<(String, Current, Chosen)>>> = Rc::default();
    let c2 = calls.clone();
    d.w().set_ext(Rc::new(DateChoice(Rc::new(
        move |w: &mut lince_content::world::World,
              parent,
              name: &str,
              current: Current,
              chosen: Chosen| {
            w.label(
                parent,
                lince_content::style::LayoutStyle::default().min_h(28.0),
                lince_content::style::TextStyle {
                    face: 0,
                    size: 13.0,
                    line_height: 1.3,
                    colour: 0xff,
                },
                "▦",
            );
            c2.borrow_mut().push((name.to_string(), current, chosen));
        },
    ))));
    d.w().add_item(
        CASTLE,
        "Record Castle",
        r.builder(Kind::Castle(CastleDef {
            record: None,
            sub: VIEW_SUB,
            find: FIND,
            mode: Default::default(),
        })),
    );
    d.place(CASTLE, [0.0, 0.0], create::SIZE, Lod::Live);
    d.focus = Some(CASTLE);
    pump(&mut d);
    d.attach();
    let names: Vec<String> = calls.borrow().iter().map(|c| c.0.clone()).collect();
    assert_eq!(
        names,
        ["Start date", "Due date"],
        "one beside each date field, nowhere else"
    );
    let [start, due, estimate] = ["Start", "Due", "Estimate (minutes)"].map(|name| {
        let field = d.find(Role::TextInput, name).unwrap();
        let [_, top, _, height] = d.node_rect(field).unwrap();
        (top, height)
    });
    assert_eq!(start, due);
    assert_eq!(start, estimate);
    let (current, chosen) = {
        let c = calls.borrow();
        (c[1].1.clone(), c[1].2.clone())
    };
    assert_eq!(
        current(d.w()),
        None,
        "a blank field: the popup opens on this month"
    );
    chosen(d.w(), 20_787);
    pump(&mut d);
    assert_eq!(
        field_text(&d, Role::TextInput, "Due").as_deref(),
        Some("2026-11-30"),
        "the day chosen, as a date"
    );
    assert_eq!(
        current(d.w()),
        Some(20_787),
        "the popup opens on the field's day"
    );
    assert_eq!(
        finds(&d).last(),
        Some(&vec![pair("due_date", "2026-11-30")]),
        "and narrows the matches like typed text"
    );
}

#[test]
fn at_most_a_hundred_matches_show_and_a_line_says_how_many_there_are() {
    use lince_content::bus::Snapshot;
    let (mut d, _r) = opened();
    let keys: Vec<u64> = (0..150).map(|k| 1_000 + k).collect();
    let rows: Vec<lince_content::bus::Row> = keys
        .iter()
        .take(100)
        .map(|k| row(*k, &[("head", text(&format!("Record {k}")))]))
        .collect();
    d.c.bus.push_back(Envelope {
        stamp: 1,
        body: Body::Snapshot(Box::new(Snapshot {
            sub: FIND,
            rev: 1,
            total: 150,
            keys: Arc::from(keys),
            window: 0..100,
            rows: Arc::from(rows),
        })),
    });
    pump(&mut d);
    assert_eq!(
        label_text(&d, "Matches status").as_deref(),
        Some("100 of 150 matches shown. Keep typing to narrow the list.")
    );
    let list = d.find(Role::List, "Matches").expect("the matches");
    assert_eq!(
        d.c.w.lists.get(&list).map(|l| l.count),
        Some(100),
        "a hundred rows, not one per match"
    );
}

#[test]
fn create_sends_one_creation_and_shows_the_new_record_in_place() {
    let (mut d, _r) = opened();
    d.text(" Buy milk ");
    d.press(keysym::TAB);
    pump(&mut d);
    d.text(" milk ");
    d.press(keysym::ESCAPE);
    pump(&mut d);
    d.click(Role::TextInput, "Estimate (minutes)").unwrap();
    d.focus = Some(CASTLE);
    d.text("30");
    d.click(Role::Button, "Add assignee").unwrap();
    pump(&mut d);
    d.click(Role::TextInput, "Assignee (slug or identity)")
        .unwrap();
    d.focus = Some(CASTLE);
    d.text("@ana");
    pump(&mut d);
    d.click(Role::Button, "Create").unwrap();
    pump(&mut d);
    let a = actions(&d);
    assert_eq!(a.len(), 1);
    let RecordAction::Create {
        identity,
        head,
        slug,
        estimate,
        assignees,
        quantity,
        ..
    } = &a[0].1
    else {
        panic!("a creation")
    };
    assert!(
        identity.starts_with("r_") && identity.len() == 28,
        "an identity fixed when the form opened"
    );
    assert_eq!(
        (
            &**head,
            slug.as_deref(),
            estimate.as_deref(),
            quantity.as_deref()
        ),
        (" Buy milk ", Some("milk"), Some("30"), None),
        "the title as typed, the slug trimmed, no quantity"
    );
    assert_eq!(assignees, &vec![Arc::<str>::from("@ana")]);
    assert_eq!(status(&d), create::CREATING);
    d.click(Role::Button, "Create").unwrap();
    pump(&mut d);
    assert_eq!(actions(&d).len(), 1);
    created(&mut d, 2, a[0].0, 99);
    pump(&mut d);
    assert!(
        subscriptions(&d)
            .iter()
            .any(|(s, q)| *s == VIEW_SUB && q == "record 99"),
        "the new Record's full view, in place"
    );
    assert!(d.find(Role::Label, create::HEADING).is_none());
}

#[test]
fn a_refusal_keeps_every_value_and_the_same_identity_is_sent_again() {
    let (mut d, _r) = opened();
    d.text("Buy milk");
    d.click(Role::TextInput, "Estimate (minutes)").unwrap();
    d.focus = Some(CASTLE);
    d.text("soon");
    pump(&mut d);
    d.click(Role::Button, "Create").unwrap();
    pump(&mut d);
    assert_eq!(status(&d), create::BAD_ESTIMATE);
    assert!(actions(&d).is_empty(), "refused before sending");
    d.click(Role::TextInput, "Estimate (minutes)").unwrap();
    d.focus = Some(CASTLE);
    for _ in 0..4 {
        d.press(keysym::BACKSPACE);
    }
    pump(&mut d);
    d.click(Role::Button, "Create").unwrap();
    pump(&mut d);
    let first = actions(&d);
    receipt(
        &mut d,
        2,
        first[0].0,
        Some("store: encountered unexpected or invalid data: invalid slug `bad slug`"),
    );
    pump(&mut d);
    assert_eq!(
        status(&d),
        "store: encountered unexpected or invalid data: invalid slug `bad slug`"
    );
    assert_eq!(
        field_text(&d, Role::TextInput, "Title").as_deref(),
        Some("Buy milk"),
        "every value kept"
    );
    d.click(Role::Button, "Create").unwrap();
    pump(&mut d);
    let again = actions(&d);
    let id = |a: &RecordAction| {
        if let RecordAction::Create { identity, .. } = a {
            identity.clone()
        } else {
            Arc::from("")
        }
    };
    assert_eq!(
        id(&again[1].1),
        id(&first[0].1),
        "the same identity: a repeated creation returns the first Record"
    );
}

#[test]
fn rows_are_added_and_removed_and_at_most_forty_of_each() {
    let (mut d, _r) = opened();
    d.click(Role::Button, "Add work log").unwrap();
    pump(&mut d);
    assert!(
        d.find(Role::TextInput, "Work started (date, time and timezone)")
            .is_some()
    );
    assert!(d.find(Role::TextInput, "Work ended (optional)").is_some());
    let title = d
        .find(Role::TextInput, "Title")
        .and_then(|n| d.node_rect(n))
        .expect("the title");
    d.wheel([title[0] + 20.0, title[1] + 10.0], 2000.0);
    pump(&mut d);
    d.click(Role::Button, "Remove").unwrap();
    pump(&mut d);
    assert!(
        d.find(Role::TextInput, "Work started (date, time and timezone)")
            .is_none()
    );
    let add = d.find(Role::Button, "Add assignee").expect("the button");
    d.c.w.set_focus(Some(add));
    for _ in 0..41 {
        d.press(keysym::RETURN);
        pump(&mut d);
    }
    let n = d
        .c
        .w
        .rows
        .semantics
        .values()
        .filter(|s| {
            s.role == Role::TextInput && s.name.as_deref() == Some("Assignee (slug or identity)")
        })
        .count();
    assert_eq!(n, create::ROWS_MAX, "further presses do nothing");
}

#[test]
fn cancel_removes_the_castle() {
    let (mut d, _r) = opened();
    d.text("Buy milk");
    pump(&mut d);
    d.click(Role::Button, "Cancel").unwrap();
    pump(&mut d);
    assert!(
        !d.c.w.items.contains_key(&CASTLE),
        "the castle went, unsaved"
    );
    assert!(actions(&d).is_empty());
}

#[test]
fn create_and_highlighted_matches_keep_the_interface_text_colour() {
    use lince_controls::look;

    let (d, _r) = matched();
    let create = d.find(Role::Button, "Create").unwrap();
    let first = d.find(Role::Button, "Buy milk  @milk").unwrap();
    let w = &d.c.w;
    for (button, background) in [(create, create), (first, w.rows.parent[first as usize])] {
        let theme = w.theme_of(w.rows.item[button as usize]);
        let ink = theme.colour(look::INK);
        let text = w.styles.t(w.rows.text_style(button).unwrap());
        let fill = w.styles.v(w.rows.vstyle[background as usize]).fill;
        assert_eq!(fill, theme.colour(look::PRIMARY_FILL));
        assert_eq!(text.colour, ink);
        assert_eq!(theme.readable_text_on(text.colour, fill), ink);
    }
}

#[test]
fn the_form_stays_within_the_placed_castle_and_its_fields_scroll() {
    let (d, _r) = opened();
    for name in ["Create", "Cancel"] {
        let b = d.find(Role::Button, name).expect(name);
        let r = d.node_rect(b).unwrap();
        assert!(
            r[1] + r[3] <= create::SIZE[1],
            "{name} lies within the castle: {r:?}"
        );
    }
    let title = d.find(Role::TextInput, "Title").expect("the title");
    let fields = d.c.w.rows.parent[d.c.w.rows.parent[title as usize] as usize];
    let fr = d.node_rect(fields).unwrap();
    assert!(
        fr[3] < 860.0,
        "the fields scroll in what the castle leaves them: {fr:?}"
    );
}

#[test]
fn a_castle_built_again_keeps_what_was_typed() {
    let (mut d, r) = opened();
    d.text("Buy milk");
    pump(&mut d);
    d.demand(CASTLE, Lod::Hidden);
    pump(&mut d);
    d.demand(CASTLE, Lod::Live);
    pump(&mut d);
    d.attach();
    assert_eq!(
        field_text(&d, Role::TextInput, "Title").as_deref(),
        Some("Buy milk")
    );
    assert_eq!(
        r.settings(d.w(), CASTLE),
        Some(Kind::Castle(CastleDef {
            record: None,
            sub: VIEW_SUB,
            find: FIND,
            mode: Default::default()
        })),
        "nothing of the form is saved"
    );
}
