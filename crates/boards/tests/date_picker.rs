//! The date picker of a Record's date fields (C58–C69) through the stage double: the popup's
//! placement is played by the test as the Stage would.

mod common;

use common::{row, snapshot};
use lince_boards::date::days_from_civil;
use lince_boards::date_picker::{DateEnd, START_AFTER_END, date_button};
use lince_content::bus::{Request, SubDemand, Value};
use lince_content::harness::{StageDouble, Wait};
use lince_content::rows::Role;
use lince_content::vocab::Lod;
use lince_content::world::World;
use lince_wire::ShellRequest;
use std::rc::Rc;

const RECORD: u64 = 7;

/// Places the popups Content asked for, as the Stage does.
fn place_popups(d: &mut StageDouble) {
    let asked: Vec<u32> = std::mem::take(&mut d.shell)
        .into_iter()
        .filter_map(|r| {
            if let ShellRequest::Popup { popup, .. } = r {
                Some(popup)
            } else {
                None
            }
        })
        .collect();
    for p in asked {
        d.place(p, [600.0, 100.0], [360.0, 400.0], Lod::Live);
        d.w().hit_dirty.insert(p);
    }
    d.pump();
}

#[test]
fn the_picker_shows_the_fields_month_and_a_day_click_writes_the_field_at_once() {
    let (mut d, _b) = common::setup();
    let (start, due) = (days_from_civil(2026, 10, 8), days_from_civil(2026, 10, 23));
    d.w().add_item(
        1,
        "Record",
        Rc::new(|w: &mut World, _, root| {
            let ids: Vec<u32> = ["start_date", "due_date"]
                .iter()
                .filter_map(|n| w.schema.id(n))
                .collect();
            w.subscribe(
                40,
                "record 7".into(),
                SubDemand {
                    live: true,
                    window: 0..1,
                    fields: ids.into(),
                    keys_only: false,
                },
            );
            date_button(w, root, RECORD, DateEnd::Start);
            date_button(w, root, RECORD, DateEnd::Due);
        }),
    );
    d.place(1, [0.0, 0.0], [300.0, 80.0], Lod::Live);
    d.pump();
    d.attach();
    snapshot(
        &mut d,
        40,
        1,
        vec![row(
            RECORD,
            &[
                ("start_date", Value::Date(start)),
                ("due_date", Value::Date(due)),
            ],
        )],
    );
    d.pump();
    d.click(Role::Button, "Choose due date").unwrap();
    place_popups(&mut d);
    d.wait(Wait::Visible(Role::Button, "Choose month".into()), 3)
        .unwrap();
    assert_eq!(
        d.c.w
            .text_of(d.find(Role::Button, "Choose month").unwrap())
            .as_deref(),
        Some("October")
    );
    assert_eq!(
        d.c.w
            .text_of(d.find(Role::Button, "Choose Start date").unwrap())
            .as_deref(),
        Some("Start: 2026-10-08")
    );
    assert_eq!(
        d.c.w
            .text_of(d.find(Role::Button, "Choose End date").unwrap())
            .as_deref(),
        Some("End: 2026-10-23")
    );
    d.click(Role::Button, "Select 2026-10-25").unwrap();
    assert!(d.c.w.store.out.iter().any(|r| matches!(r, Request::Mutate { record: RECORD, value: Value::Date(x), .. } if *x == days_from_civil(2026, 10, 25))));
    d.wait(Wait::Visible(Role::Button, "Choose End date".into()), 3)
        .unwrap();
    assert_eq!(
        d.c.w
            .text_of(d.find(Role::Button, "Choose End date").unwrap())
            .as_deref(),
        Some("End: 2026-10-25")
    );
    d.click(Role::Button, "Choose Start date").unwrap();
    d.click(Role::Button, "Next month").unwrap();
    d.click(Role::Button, "Select 2026-11-02").unwrap();
    d.wait(
        Wait::Value(
            Role::Label,
            "Calendar notice".into(),
            START_AFTER_END.into(),
        ),
        3,
    )
    .unwrap();
    d.click(Role::Button, "Choose year").unwrap();
    d.click(Role::Button, "2027").unwrap();
    assert_eq!(
        d.c.w
            .text_of(d.find(Role::Button, "Choose year").unwrap())
            .as_deref(),
        Some("2027")
    );
    d.click(Role::Button, "Close calendar").unwrap();
    d.pump();
    assert!(
        d.shell
            .iter()
            .any(|r| matches!(r, ShellRequest::ClosePopup { .. })),
        "the popup closes"
    );
}

#[test]
fn a_hosts_picker_gives_the_day_clicked_back_and_writes_nothing() {
    use lince_boards::date_picker::date_choice;
    use std::cell::Cell;
    let (mut d, _b) = common::setup();
    let kept: Rc<Cell<Option<i32>>> = Rc::new(Cell::new(Some(days_from_civil(2026, 3, 14))));
    let k = kept.clone();
    d.w().add_item(
        1,
        "Form",
        Rc::new(move |w: &mut World, _, root| {
            let (k1, k2) = (k.clone(), k.clone());
            date_choice(
                w,
                root,
                "Choose date and time",
                Rc::new(move |_| k1.get()),
                Rc::new(move |_, day| k2.set(Some(day))),
            );
        }),
    );
    d.place(1, [0.0, 0.0], [300.0, 80.0], Lod::Live);
    d.pump();
    d.attach();
    d.click(Role::Button, "Choose date and time").unwrap();
    place_popups(&mut d);
    d.wait(Wait::Visible(Role::Button, "Choose month".into()), 3)
        .unwrap();
    assert_eq!(
        d.c.w
            .text_of(d.find(Role::Button, "Choose month").unwrap())
            .as_deref(),
        Some("March")
    );
    assert!(
        d.find(Role::Button, "Choose Start date").is_none(),
        "a host's day has no field buttons"
    );
    d.click(Role::Button, "Next month").unwrap();
    d.click(Role::Button, "Previous month").unwrap();
    let day = d.find(Role::Button, "Select 2026-03-05").unwrap();
    d.w().set_focus(Some(day));
    d.press(lince_content::text::keys::keysym::ESCAPE);
    d.pump();
    assert!(
        std::mem::take(&mut d.shell)
            .iter()
            .any(|r| matches!(r, ShellRequest::ClosePopup { .. })),
        "Escape closes it"
    );
    d.click(Role::Button, "Choose date and time").unwrap();
    place_popups(&mut d);
    d.wait(Wait::Visible(Role::Button, "Select 2026-03-20".into()), 3)
        .unwrap();
    d.click(Role::Button, "Select 2026-03-20").unwrap();
    d.pump();
    assert_eq!(kept.get(), Some(days_from_civil(2026, 3, 20)));
    assert!(
        !d.c.w
            .store
            .out
            .iter()
            .any(|r| matches!(r, Request::Mutate { .. })),
        "nothing written"
    );
    assert!(
        d.shell
            .iter()
            .any(|r| matches!(r, ShellRequest::ClosePopup { .. })),
        "the popup closes"
    );
}
