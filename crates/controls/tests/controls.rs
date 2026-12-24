//! The shared controls through the test protocol on the stage double (parity DD, SL, CP, QF,
//! SE): every press goes through the hit test, every key through Content's focus, and the
//! Stage's part of the popups is played by the rig (`common`).

mod common;

use common::{Rig, receipt};
use lince_content::bus::Value;
use lince_content::harness::Wait;
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NodeIdx, Role};
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::text::keys::keysym;
use lince_content::world::{Builder, World};
use lince_controls::look;
use lince_controls::{self as controls, DropdownDef, ScheduleTarget, SliderDef, schedule};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

const HOST: u32 = 7;

/// A panel item at (40, 40) of `w` × 600 whose rows `build` makes.
fn host(rig: &mut Rig, width: f32, build: impl Fn(&mut World, NodeIdx) + 'static) {
    let b: Builder = Rc::new(move |w: &mut World, _item, root| {
        let col = w.node(
            root,
            lince_content::rows::NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .pad(10.0)
                .gap(8.0),
            Visual {
                fill: look::PANEL,
                ..Visual::NONE
            },
        );
        build(w, col);
    });
    rig.item(HOST, "Panel", [40.0, 40.0], [width, 600.0], b);
    rig.d.attach();
    rig.pump();
}

fn signal<T: 'static>(rig: &mut Rig, v: T) -> Signal<T> {
    let root = rig.w().rt.root();
    rig.w().within(root, |w| w.signal(v))
}

fn opts(v: &[&str]) -> Vec<Arc<str>> {
    v.iter().map(|s| Arc::from(*s)).collect()
}

/// A panel with a button "Open list": its popup holds a list of `count` rows ("Row 0", …), each a
/// button, and a button "Above" over the list. `escape_closes` runs when the popup is built —
/// before any row exists when `count` is 0 then. Returns how often the popup closed by Escape.
fn list_popup(rig: &mut Rig, count: Signal<u32>) -> Rc<Cell<u32>> {
    use lince_content::list::{ListDef, RowBuilder};
    use lince_content::rows::NodeKind;
    use lince_content::vocab::{PopupSide, layer};
    use lince_controls::popup::{self, PopupDef};
    let escaped = Rc::new(Cell::new(0u32));
    let e = escaped.clone();
    host(rig, 360.0, move |w, col| {
        let anchor: Rc<Cell<NodeIdx>> = Rc::new(Cell::new(lince_content::rows::NIL));
        let (a, e) = (anchor.clone(), e.clone());
        let b = look::button(w, col, "Open list", move |w| {
            let e = e.clone();
            let build: Builder = Rc::new(move |w: &mut World, item, root| {
                look::button(w, root, "Above", |_| {});
                let rows: RowBuilder = Rc::new(|w: &mut World, list: NodeIdx, index| {
                    let row = w.owner_node(
                        list,
                        NodeKind::Box,
                        LayoutStyle::row()
                            .w(Sizing::Fill(1.0))
                            .h(Sizing::Fixed(28.0)),
                        Visual::NONE,
                    );
                    let i = w.peek(index).unwrap_or(0);
                    look::button(w, row, &format!("Row {i}"), |_| {});
                    row
                });
                let list = w.list(
                    root,
                    LayoutStyle::column()
                        .w(Sizing::Fill(1.0))
                        .h(Sizing::Fill(1.0)),
                    Visual::NONE,
                    ListDef {
                        count: 0,
                        row_h: 28.0,
                        estimate: None,
                    },
                    rows,
                );
                let e = e.clone();
                popup::escape_closes(
                    w,
                    root,
                    Rc::new(move |w: &mut World| {
                        e.set(e.get() + 1);
                        popup::close(w, item);
                    }),
                );
                w.effect(move |w| {
                    let n = w.get(count);
                    w.untrack(|w| w.set_list_count(list, n));
                });
            });
            popup::open(
                w,
                a.get(),
                PopupDef {
                    title: "List".into(),
                    size: [240.0, 200.0],
                    side: PopupSide::Below,
                    layer: layer::MENU,
                },
                build,
                None,
            );
        });
        anchor.set(b);
    });
    escaped
}

#[test]
fn popup_escape_closes_from_a_row_built_after_the_popup() {
    let mut rig = Rig::new([1280.0, 800.0]);
    let count = signal(&mut rig, 0u32);
    let escaped = list_popup(&mut rig, count);
    rig.click(Role::Button, "Open list");
    assert_eq!(rig.popups().len(), 1);
    assert!(
        !rig.has(Role::Button, "Row 0"),
        "no row exists when the popup is built"
    );
    rig.w().set(count, 3);
    rig.pump();
    rig.d.attach();
    let row = rig.find(Role::Button, "Row 1");
    rig.focus(row);
    rig.press(keysym::ESCAPE);
    assert!(
        rig.popups().is_empty(),
        "Escape on a row built later closes the popup"
    );
    assert_eq!(escaped.get(), 1, "once");
    rig.click(Role::Button, "Open list");
    let above = rig.find(Role::Button, "Above");
    rig.focus(above);
    rig.press(keysym::ESCAPE);
    assert!(rig.popups().is_empty());
    assert_eq!(
        escaped.get(),
        2,
        "its own handler ran, not the root's as well"
    );
    rig.click(Role::Button, "Open list");
    let popup = rig.popups()[0];
    rig.d.focus = Some(popup);
    rig.w().set_focus(None);
    rig.pump();
    rig.press(keysym::ESCAPE);
    assert!(
        rig.popups().is_empty(),
        "nothing focused in the popup: Escape closes it"
    );
    assert_eq!(escaped.get(), 3);
}

/// A panel with a button "Open form": its popup holds a button "First" and, only while `shown`,
/// a part an effect builds: the text field "Later" and the button "Apply". `escape_closes` runs
/// when the popup is built, before the part exists when `shown` is false then. Returns how often
/// the popup closed by Escape.
fn form_popup(rig: &mut Rig, shown: Signal<bool>) -> Rc<Cell<u32>> {
    use lince_content::vocab::{PopupSide, layer};
    use lince_controls::popup::{self, PopupDef};
    let escaped = Rc::new(Cell::new(0u32));
    let e = escaped.clone();
    host(rig, 360.0, move |w, col| {
        let anchor: Rc<Cell<NodeIdx>> = Rc::new(Cell::new(lince_content::rows::NIL));
        let (a, e) = (anchor.clone(), e.clone());
        let b = look::button(w, col, "Open form", move |w| {
            let e = e.clone();
            let build: Builder = Rc::new(move |w: &mut World, item, root| {
                w.set_layout(
                    root,
                    LayoutStyle::column()
                        .w(Sizing::Fill(1.0))
                        .h(Sizing::Fill(1.0))
                        .pad(8.0)
                        .gap(6.0),
                );
                look::button(w, root, "First", |_| {});
                let e = e.clone();
                popup::escape_closes(
                    w,
                    root,
                    Rc::new(move |w: &mut World| {
                        e.set(e.get() + 1);
                        popup::close(w, item);
                    }),
                );
                w.effect(move |w| {
                    if w.get(shown) {
                        w.untrack(|w| {
                            look::input(
                                w,
                                root,
                                LayoutStyle::default().w(Sizing::Fill(1.0)),
                                "Later",
                                "",
                                64,
                            );
                            look::button(w, root, "Apply", |_| {});
                        });
                    }
                });
            });
            popup::open(
                w,
                a.get(),
                PopupDef {
                    title: "Form".into(),
                    size: [240.0, 160.0],
                    side: PopupSide::Below,
                    layer: layer::MENU,
                },
                build,
                None,
            );
        });
        anchor.set(b);
    });
    escaped
}

#[test]
fn popup_escape_closes_from_a_text_field_made_after_the_popup() {
    let mut rig = Rig::new([1280.0, 800.0]);
    let shown = signal(&mut rig, false);
    let escaped = form_popup(&mut rig, shown);
    rig.click(Role::Button, "Open form");
    assert_eq!(rig.popups().len(), 1);
    assert!(
        !rig.has(Role::TextInput, "Later"),
        "no field exists when the popup is built"
    );
    rig.w().set(shown, true);
    rig.pump();
    rig.d.attach();
    let later = rig.find(Role::TextInput, "Later");
    rig.click_node(later);
    assert_eq!(rig.focused(), Some(later));
    rig.text("abc");
    assert_eq!(look::field_text(&rig.d.c.w, later), "abc");
    rig.press(keysym::ESCAPE);
    assert!(
        rig.popups().is_empty(),
        "Escape in a field made later closes the popup"
    );
    assert_eq!(escaped.get(), 1, "once");
    rig.w().set(shown, false);
    rig.pump();
    rig.click(Role::Button, "Open form");
    rig.w().set(shown, true);
    rig.pump();
    let first = rig.find(Role::Button, "First");
    rig.focus(first);
    rig.tab();
    assert!(rig.focused_is(Role::TextInput, "Later"));
    rig.press(keysym::ESCAPE);
    assert!(rig.popups().is_empty());
    assert_eq!(escaped.get(), 2);
    rig.click(Role::Button, "Open form");
    rig.w().set(shown, false);
    rig.pump();
    rig.w().set(shown, true);
    rig.pump();
    let (later, apply) = (
        rig.find(Role::TextInput, "Later"),
        rig.find(Role::Button, "Apply"),
    );
    for n in [later, apply, later, apply] {
        rig.focus(n);
    }
    rig.press(keysym::ESCAPE);
    assert!(rig.popups().is_empty());
    assert_eq!(escaped.get(), 3, "once, not once per visit");
    rig.click(Role::Button, "Open form");
    let later = rig.find(Role::TextInput, "Later");
    rig.click_node(later);
    rig.press(keysym::ESCAPE);
    assert!(rig.popups().is_empty());
    assert_eq!(escaped.get(), 4);
}

#[test]
fn dd_the_mandatory_cases_steps_on_a_dropdown() {
    let mut rig = Rig::new([1280.0, 800.0]);
    let v = signal(&mut rig, 0usize);
    host(&mut rig, 360.0, move |w, col| {
        controls::select(w, col, "Condition", opts(&["Text contains", "Kind"]), v);
    });
    let toggle = rig.find(Role::ComboBox, "Condition");
    assert_eq!(rig.text_of(toggle), "Text contains");
    assert!(
        rig.readable(Role::Label, "Text contains"),
        "the caption is shaped and readable"
    );
    assert!(
        !rig.has(Role::Button, "Kind"),
        "closed: no choices exist, none in the Tab order"
    );
    rig.click(Role::ComboBox, "Condition");
    assert_eq!(rig.popups().len(), 1, "the menu is a popup above the item");
    rig.wait(Wait::Visible(Role::Button, "Kind".into()));
    assert!(rig.readable(Role::Button, "Text contains"));
    assert!(rig.readable(Role::Button, "Kind"));
    assert!(rig.focused_is(Role::ComboBox, "Condition"));
    let tb = rig.d.node_rect(toggle).unwrap();
    let pb = rig.item_box(rig.popups()[0]).unwrap();
    assert!(
        (pb[1] - (tb[1] + tb[3] + 4.0)).abs() < 0.5 && (pb[0] - tb[0]).abs() < 0.5,
        "{pb:?} under {tb:?}"
    );
    rig.tab();
    assert!(rig.focused_is(Role::Button, "Text contains"));
    rig.tab();
    assert!(rig.focused_is(Role::Button, "Kind"));
    rig.press(keysym::ESCAPE);
    assert!(rig.focused_is(Role::ComboBox, "Condition"));
    assert!(!rig.has(Role::Button, "Kind") && rig.popups().is_empty());
    assert_eq!(rig.text_of(toggle), "Text contains");
    rig.press(keysym::RETURN);
    assert!(rig.has(Role::Button, "Kind"));
    rig.tab();
    rig.tab();
    rig.press(keysym::RETURN);
    assert!(rig.popups().is_empty());
    assert_eq!(rig.text_of(toggle), "Kind");
    assert_eq!(rig.w().peek(v), Some(1));
    assert!(
        rig.focused_is(Role::ComboBox, "Condition"),
        "choosing gives the keyboard back"
    );
    assert!(rig.readable(Role::Label, "Kind"));
}

#[test]
fn dd_arrows_clicks_and_closing() {
    let mut rig = Rig::new([1280.0, 800.0]);
    let v = signal(&mut rig, 2usize);
    host(&mut rig, 360.0, move |w, col| {
        controls::select(
            w,
            col,
            "Selected Area",
            opts(&["First", "Second", "Third"]),
            v,
        );
    });
    let t = rig.find(Role::ComboBox, "Selected Area");
    rig.focus(t);
    rig.press(keysym::DOWN);
    assert_eq!(rig.popups().len(), 1);
    rig.press(keysym::DOWN);
    assert!(rig.focused_is(Role::Button, "Third"));
    rig.press(keysym::DOWN);
    assert!(rig.focused_is(Role::Button, "First"), "Down wraps");
    rig.press(keysym::UP);
    assert!(rig.focused_is(Role::Button, "Third"));
    rig.click(Role::Button, "Second");
    assert_eq!(rig.w().peek(v), Some(1));
    assert!(rig.popups().is_empty());
    rig.click(Role::ComboBox, "Selected Area");
    rig.click(Role::ComboBox, "Selected Area");
    assert!(rig.popups().is_empty());
    rig.click(Role::ComboBox, "Selected Area");
    assert_eq!(rig.popups().len(), 1);
    rig.w().release_item(HOST);
    rig.pump();
    assert!(
        rig.popups().is_empty(),
        "releasing the item closes its popup"
    );
}

#[test]
fn dd_the_keyboard_leaving_the_dropdown_closes_its_menu() {
    let mut rig = Rig::new([1280.0, 800.0]);
    let (a, b) = (signal(&mut rig, 0usize), signal(&mut rig, 0usize));
    host(&mut rig, 360.0, move |w, col| {
        controls::select(
            w,
            col,
            "Condition",
            opts(&["Text contains", "Kind", "Quantity"]),
            a,
        );
        controls::select(w, col, "Order", opts(&["Newest", "Oldest"]), b);
        look::button(w, col, "Apply", |_| {});
    });
    rig.click(Role::ComboBox, "Condition");
    assert_eq!(rig.popups().len(), 1);
    rig.tab();
    assert!(rig.focused_is(Role::Button, "Text contains"));
    rig.press(keysym::DOWN);
    assert!(rig.focused_is(Role::Button, "Kind"));
    assert_eq!(rig.popups().len(), 1, "the keyboard is in the menu");
    let toggle = rig.find(Role::ComboBox, "Condition");
    rig.focus(toggle);
    assert_eq!(rig.popups().len(), 1, "the keyboard is on the toggle");
    rig.w().set_focus(None);
    rig.pump();
    assert_eq!(rig.popups().len(), 1);
    let apply = rig.find(Role::Button, "Apply");
    rig.focus(apply);
    assert!(rig.popups().is_empty(), "the keyboard left the dropdown");
    assert_eq!(
        rig.d
            .c
            .w
            .rows
            .semantics
            .get(&toggle)
            .and_then(|s| s.expanded),
        Some(false)
    );
    assert_eq!(rig.text_of(toggle), "Text contains", "nothing was chosen");
    rig.click(Role::ComboBox, "Condition");
    let order = rig.find(Role::ComboBox, "Order");
    rig.focus(order);
    assert!(rig.popups().is_empty());
    rig.press(keysym::DOWN);
    assert_eq!(
        rig.popups().len(),
        1,
        "the other dropdown opens its own menu"
    );
    assert!(rig.has(Role::Button, "Oldest") && !rig.has(Role::Button, "Quantity"));
}

#[test]
fn dd_a_long_menu_builds_the_rows_in_view_and_the_keys_move_its_highlight() {
    let mut rig = Rig::new([1280.0, 800.0]);
    let names: Vec<Arc<str>> = (0..5000)
        .map(|i| Arc::from(format!("Choice {i:04}").as_str()))
        .collect();
    let v = signal(&mut rig, 4000usize);
    host(&mut rig, 360.0, move |w, col| {
        controls::select(w, col, "Long", names.clone(), v);
    });
    let t = rig.find(Role::ComboBox, "Long");
    rig.focus(t);
    rig.press(keysym::DOWN);
    assert_eq!(rig.popups().len(), 1);
    let list = rig.find(Role::List, "Long choices");
    let built = rig.d.c.w.lists.get(&list).map(|l| l.stats.built).unwrap();
    assert!(built < 80, "rows built for 5,000 choices: {built}");
    assert!(
        rig.has(Role::Button, "Choice 4000"),
        "opened at the chosen entry"
    );
    rig.press(keysym::DOWN);
    assert_eq!(rig.focused(), Some(list));
    rig.press(keysym::DOWN);
    rig.press(keysym::DOWN);
    rig.press(keysym::RETURN);
    assert_eq!(rig.w().peek(v), Some(4002));
    assert!(rig.popups().is_empty());
    rig.click(Role::ComboBox, "Long");
    let t = rig.find(Role::ComboBox, "Long");
    rig.focus(t);
    rig.press(keysym::TAB);
    rig.press(keysym::END);
    rig.press(keysym::RETURN);
    assert_eq!(rig.w().peek(v), Some(4999));
    rig.click(Role::ComboBox, "Long");
    rig.click(Role::Button, "Choice 4997");
    assert_eq!(rig.w().peek(v), Some(4997));
}

#[test]
fn dd_placeholders_empty_menus_and_new_choices() {
    let mut rig = Rig::new([1280.0, 800.0]);
    let choices = signal(&mut rig, Vec::<Arc<str>>::new());
    let picked = Rc::new(Cell::new(None));
    let p = picked.clone();
    host(&mut rig, 360.0, move |w, col| {
        let p = p.clone();
        controls::dropdown(
            w,
            col,
            DropdownDef {
                name: "Output to magnify",
                placeholder: "No active outputs",
            },
            move |w| w.get(choices),
            |_| None,
            move |_, i| p.set(Some(i)),
        );
    });
    let t = rig.find(Role::ComboBox, "Output to magnify");
    assert_eq!(rig.text_of(t), "No active outputs");
    rig.click(Role::ComboBox, "Output to magnify");
    assert!(rig.has(Role::Label, controls::dropdown::NO_CHOICES));
    rig.w().set(choices, opts(&["DP-1", "HDMI-A-1"]));
    rig.pump();
    assert!(rig.popups().is_empty());
    rig.click(Role::ComboBox, "Output to magnify");
    rig.click(Role::Button, "HDMI-A-1");
    assert_eq!(picked.get(), Some(1));
    rig.w().set(
        choices,
        (0..30).map(|i| Arc::from(format!("Output {i}"))).collect(),
    );
    rig.pump();
    rig.click(Role::ComboBox, "Output to magnify");
    let pb = rig.item_box(rig.popups()[0]).unwrap();
    assert!(
        (pb[3] - (8.0 * (controls::dropdown::ROW_H + 2.0) + 8.0)).abs() < 0.5,
        "{pb:?}"
    );
}

/// A page built anew from `choices` whenever they change, as the Topology Castle's is from each
/// answer of its worker, holding the dropdown "Choose object" while `shown`.
fn rebuilt_page(
    rig: &mut Rig,
    choices: Signal<Vec<Arc<str>>>,
    shown: Signal<bool>,
) -> Rc<Cell<Option<usize>>> {
    let picked = Rc::new(Cell::new(None));
    let p = picked.clone();
    host(rig, 360.0, move |w, col| {
        let p = p.clone();
        w.effect(move |w| {
            let now = w.get(choices);
            look::label(w, col, look::BODY, look::INK, "Objects");
            if !w.get(shown) {
                return;
            }
            let p = p.clone();
            controls::dropdown(
                w,
                col,
                DropdownDef {
                    name: "Choose object",
                    placeholder: "Choose object",
                },
                move |_| now.clone(),
                |_| None,
                move |_, i| p.set(Some(i)),
            );
        });
    });
    picked
}

#[test]
fn dd_a_page_built_again_keeps_its_open_menu_and_the_keyboard_on_its_choice() {
    let mut rig = Rig::new([1280.0, 800.0]);
    let choices = signal(&mut rig, opts(&["Floor", "Studio"]));
    let shown = signal(&mut rig, true);
    let picked = rebuilt_page(&mut rig, choices, shown);
    rig.click(Role::ComboBox, "Choose object");
    rig.tab();
    rig.tab();
    assert!(rig.focused_is(Role::Button, "Studio"));
    // The answer that adds the wall builds the page again while the menu is open.
    rig.w().set(choices, opts(&["Floor", "Studio", "Wall"]));
    rig.pump();
    assert_eq!(rig.popups().len(), 1, "the menu stays open");
    assert!(rig.has(Role::Button, "Wall"), "with the new choices");
    assert!(
        rig.focused_is(Role::Button, "Studio"),
        "the keyboard stays on its choice"
    );
    let toggle = rig.find(Role::ComboBox, "Choose object");
    let expanded = |rig: &Rig| {
        rig.d
            .c
            .w
            .rows
            .semantics
            .get(&toggle)
            .and_then(|s| s.expanded)
    };
    assert_eq!(expanded(&rig), Some(true), "the new toggle says it is open");
    rig.click(Role::Button, "Wall");
    assert_eq!(picked.get(), Some(2));
    assert!(rig.popups().is_empty());
    assert_eq!(expanded(&rig), Some(false));
    // Open with the keyboard on the toggle: it stays there across a rebuild.
    rig.click(Role::ComboBox, "Choose object");
    rig.w()
        .set(choices, opts(&["Floor", "Studio", "Wall", "Desk"]));
    rig.pump();
    assert_eq!(rig.popups().len(), 1);
    assert!(rig.has(Role::Button, "Desk"));
    assert!(rig.focused_is(Role::ComboBox, "Choose object"));
    // A rebuild that no longer makes the dropdown closes its menu.
    rig.w().set(shown, false);
    rig.pump();
    assert!(rig.popups().is_empty(), "no control takes the menu over");
    assert!(!rig.has(Role::Button, "Desk"));
    // A rebuild with the menu closed opens nothing.
    rig.w().set(shown, true);
    rig.pump();
    rig.w().set(choices, opts(&["Floor"]));
    rig.pump();
    assert!(rig.popups().is_empty());
}

#[test]
fn dd_a_long_menu_built_again_keeps_its_highlighted_choice() {
    let mut rig = Rig::new([1280.0, 800.0]);
    let names = |n: usize| -> Vec<Arc<str>> {
        (0..n)
            .map(|i| Arc::from(format!("Choice {i:03}").as_str()))
            .collect()
    };
    let choices = signal(&mut rig, names(100));
    let shown = signal(&mut rig, true);
    let picked = rebuilt_page(&mut rig, choices, shown);
    let t = rig.find(Role::ComboBox, "Choose object");
    rig.focus(t);
    rig.press(keysym::DOWN);
    rig.press(keysym::TAB);
    for _ in 0..3 {
        rig.press(keysym::DOWN);
    }
    rig.w().set(choices, names(120));
    rig.pump();
    assert_eq!(rig.popups().len(), 1, "the menu stays open");
    let list = rig.find(Role::List, "Choose object choices");
    assert_eq!(rig.focused(), Some(list), "the keyboard stays on the list");
    rig.press(keysym::RETURN);
    assert!(rig.popups().is_empty());
    assert_eq!(
        picked.get(),
        Some(3),
        "the choice highlighted before the rebuild"
    );
}

#[test]
fn dd_captions_follow_the_available_width() {
    for width in [120.0, 300.0] {
        let mut rig = Rig::new([1280.0, 800.0]);
        let v = signal(&mut rig, 0usize);
        host(&mut rig, width, move |w, col| {
            controls::select(
                w,
                col,
                "Shared selector",
                opts(&["First option", "Second option"]),
                v,
            );
        });
        assert!(
            rig.readable(Role::Label, "First option"),
            "caption at {width}"
        );
        rig.click(Role::ComboBox, "Shared selector");
        for name in ["First option", "Second option"] {
            assert!(rig.readable(Role::Button, name), "{name} at {width}");
        }
        rig.click(Role::Button, "Second option");
        assert!(!rig.has(Role::Button, "Second option"));
    }
}

#[test]
fn sl_keys_presses_and_the_wheel_move_the_value_by_steps() {
    let mut rig = Rig::new([1280.0, 800.0]);
    let v = signal(&mut rig, 48.0f64);
    let built = Rc::new(Cell::new(None));
    let b = built.clone();
    host(&mut rig, 400.0, move |w, col| {
        b.set(controls::slider(
            w,
            col,
            "Volume",
            SliderDef::new(0.0, 100.0, 5.0, 0, "%"),
            v,
        ));
    });
    let track = built.get().expect("a valid range builds a slider");
    assert_eq!(rig.w().peek(v), Some(50.0));
    assert_eq!(rig.value(Role::Label, "Volume value"), "50%");
    assert!(rig.readable(Role::Label, "Volume value"));
    rig.focus(track);
    rig.press(keysym::RIGHT);
    assert_eq!(rig.w().peek(v), Some(55.0));
    rig.press(keysym::DOWN);
    rig.press(keysym::DOWN);
    assert_eq!(rig.w().peek(v), Some(45.0));
    rig.press(keysym::END);
    assert_eq!(rig.w().peek(v), Some(100.0));
    rig.press(0xff56);
    assert_eq!(rig.w().peek(v), Some(50.0), "Page Down: ten steps");
    rig.press(keysym::HOME);
    assert_eq!(rig.w().peek(v), Some(0.0));
    rig.press(keysym::LEFT);
    assert_eq!(rig.w().peek(v), Some(0.0), "it stops at the start");
    assert_eq!(rig.value(Role::Label, "Volume value"), "0%");
    let (vt, flags, regions) = rig
        .value_track(HOST, track)
        .expect("the track's value region");
    assert!(flags & lince_wire::hit_flags::VALUE != 0);
    assert_eq!((vt.axes, vt.steps), ([true, false], [20, 0]));
    assert!(vt.thumb != 0 && vt.at1[0] > vt.at0[0], "{vt:?}");
    let reading = rig.find(Role::Label, "Volume value");
    let map = &rig.d.items[&HOST].hit.last().unwrap().0;
    assert_eq!(regions, 3, "panel, slider track and copyable readout");
    assert!(map.regions().iter().any(|region| {
        region.target == lince_wire::NodeRef(reading)
            && region.flags & lince_wire::hit_flags::VALUE == 0
    }));
    assert_eq!(
        map.regions()
            .iter()
            .filter(|region| region.flags & lince_wire::hit_flags::VALUE != 0)
            .count(),
        1,
        "only the track should change the value"
    );
    rig.drag_value(track, &[[1.0, 0.0]]);
    assert_eq!(rig.w().peek(v), Some(100.0));
    assert!(rig.focused() == Some(track));
    rig.drag_value(track, &[[0.5, 0.0], [0.27, 0.0], [0.52, 0.0]]);
    assert_eq!(rig.w().peek(v), Some(50.0));
    assert_eq!(rig.value(Role::Label, "Volume value"), "50%");
    let mid = 50.0;
    rig.wheel_on(track, 2.0);
    assert_eq!(rig.w().peek(v), Some(mid - 10.0));
    let w = rig.w();
    let x = w.signal(1.0f64);
    let root = w.items[&HOST].root;
    assert!(controls::slider(w, root, "Bad", SliderDef::new(0.0, 0.0, 1.0, 0, ""), x).is_none());
}

/// The colours a picker reported, in order.
type Changes = Rc<RefCell<Vec<[u8; 4]>>>;

fn picker(rig: &mut Rig, start: [u8; 4], alpha: bool) -> (Signal<[u8; 4]>, Changes) {
    let v = signal(rig, start);
    let changes = Rc::new(RefCell::new(Vec::new()));
    let c = changes.clone();
    let root = rig.w().rt.root();
    rig.w().within(root, |w| {
        let mut first = true;
        w.effect(move |w| {
            let x = w.get(v);
            if !std::mem::take(&mut first) {
                c.borrow_mut().push(x);
            }
        });
    });
    host(rig, 400.0, move |w, col| {
        controls::colour_picker(w, col, "Test", v, alpha);
    });
    (v, changes)
}

#[test]
fn cp_sliders_square_strip_and_hex_share_one_colour_without_duplicate_changes() {
    let mut rig = Rig::new([1280.0, 800.0]);
    let (v, changes) = picker(&mut rig, [18, 52, 86, 128], true);
    assert_eq!(
        rig.value(Role::TextInput, "Test color, hex value"),
        "#12345680"
    );
    rig.click(Role::Button, "Choose Test color");
    assert_eq!(rig.popups().len(), 1);
    for name in ["Test Red", "Test Green", "Test Blue", "Test Opacity"] {
        assert!(rig.has(Role::Slider, name), "{name}");
    }
    assert_eq!(rig.value(Role::Label, "Test Red value"), "18");
    assert_eq!(rig.value(Role::Label, "Test Opacity value"), "50%");
    rig.set_value(Role::TextInput, "Test color, hex value", "#C8645600");
    assert_eq!(rig.w().peek(v), Some([200, 100, 86, 0]));
    assert_eq!(rig.value(Role::Label, "Test Red value"), "200");
    assert_eq!(rig.value(Role::Label, "Test Opacity value"), "0%");
    assert_eq!(*changes.borrow(), [[200, 100, 86, 0]]);
    rig.set_value(Role::TextInput, "Test color, hex value", "#aBc");
    assert_eq!(rig.w().peek(v), Some([170, 187, 204, 255]));
    for (name, want) in [
        ("Test Red value", "170"),
        ("Test Green value", "187"),
        ("Test Blue value", "204"),
        ("Test Opacity value", "100%"),
    ] {
        assert_eq!(rig.value(Role::Label, name), want);
    }
    assert_eq!(changes.borrow().len(), 2);
    let blue = rig.find(Role::Slider, "Test Blue");
    rig.focus(blue);
    rig.press(keysym::RIGHT);
    assert_eq!(rig.w().peek(v), Some([170, 187, 205, 255]));
    assert_eq!(
        rig.value(Role::TextInput, "Test color, hex value"),
        "#AABBCD"
    );
    assert_eq!(changes.borrow().len(), 3);
    let popup = rig.popups()[0];
    let sq = rig.find(Role::Group, "Test saturation and value");
    let strip = rig.find(Role::Group, "Test hue");
    let (vt, _, regions) = rig
        .value_track(popup, sq)
        .expect("the square's value region");
    assert_eq!((vt.axes, vt.steps), ([true, true], [0, 0]));
    assert!(vt.thumb != 0);
    assert_eq!(
        rig.value_track(popup, strip)
            .expect("the strip's value region")
            .0
            .axes,
        [true, false]
    );
    assert!(
        regions < 24,
        "the frame, two value regions, four sliders and Escape's keys: {regions}"
    );
    rig.drag_value(sq, &[[1.0, 0.0]]);
    let c = rig.w().peek(v).unwrap();
    let [h, s, val] = controls::colour::to_hsv(c);
    assert!(
        (s - 1.0).abs() < 0.01 && (val - 1.0).abs() < 0.01 && (h - 210.0).abs() < 3.0,
        "{c:?}"
    );
    let n0 = changes.borrow().len();
    let path: Vec<[f32; 2]> = (0..=40)
        .map(|k| [1.0 - k as f32 / 80.0, k as f32 / 80.0])
        .chain((0..=40).map(|k| [0.5 + k as f32 / 80.0, 0.5 - k as f32 / 80.0]))
        .collect();
    rig.drag_value(sq, &path);
    assert_eq!(
        rig.w().peek(v),
        Some(c),
        "back at the corner, the same colour"
    );
    assert!(
        changes.borrow().len() > n0 + 40,
        "one change per new colour"
    );
    rig.drag_value(strip, &[[0.0, 0.0]]);
    assert_eq!(rig.w().peek(v), Some([255, 0, 0, 255]));
    assert_eq!(
        rig.value(Role::TextInput, "Test color, hex value"),
        "#FF0000"
    );
    let n = changes.borrow().len();
    rig.press(keysym::ESCAPE);
    assert!(rig.popups().is_empty());
    assert!(rig.focused_is(Role::Button, "Choose Test color"));
    assert_eq!(changes.borrow().len(), n);
}

#[test]
fn cp_invalid_hex_keeps_the_last_colour_and_opaque_pickers_reject_alpha() {
    let mut rig = Rig::new([1280.0, 800.0]);
    let (v, changes) = picker(&mut rig, [18, 52, 86, 128], false);
    assert_eq!(rig.w().peek(v), Some([18, 52, 86, 255]), "forced opaque");
    changes.borrow_mut().clear();
    for bad in ["#12", "#12ggff", "💜ab", "ééé", "#12345600"] {
        rig.set_value(Role::TextInput, "Test color, hex value", bad);
        assert_eq!(rig.w().peek(v), Some([18, 52, 86, 255]), "{bad}");
        assert_eq!(
            rig.value(Role::Label, "Test color error"),
            "Use an opaque color: #RGB or #RRGGBB."
        );
    }
    assert!(changes.borrow().is_empty());
    rig.click(Role::Button, "Choose Test color");
    assert!(
        !rig.has(Role::Slider, "Test Opacity"),
        "no opacity without transparency"
    );
    let blue = rig.find(Role::Slider, "Test Blue");
    rig.focus(blue);
    rig.press(keysym::END);
    assert_eq!(
        rig.value(Role::TextInput, "Test color, hex value"),
        "#1234FF"
    );
    assert_eq!(rig.value(Role::Label, "Test color error"), "");
    assert_eq!(*changes.borrow(), [[18, 52, 255, 255]]);
}

#[test]
fn qf_forms_keep_edits_check_required_fields_and_collect_choices() {
    let mut rig = Rig::new([1280.0, 800.0]);
    let form = Rc::new(RefCell::new(None));
    let f = form.clone();
    let schema = r#"{"type":"object","properties":{
        "name":{"type":"string","minLength":2,"title":"Name"},
        "count":{"type":"integer","minimum":1,"default":2},
        "agree":{"type":"boolean","description":"Shared with the thread"},
        "choices":{"type":"array","items":{"type":"string","enum":["left","right"]},"minItems":1}
    },"required":["name","count","agree","choices"]}"#;
    host(&mut rig, 500.0, move |w, col| {
        *f.borrow_mut() =
            Some(controls::question_form(w, col, schema, None).expect("a valid form"));
    });
    let form = form.borrow().clone().unwrap();
    for label in [
        "Name *",
        "count *",
        "agree *",
        "choices *",
        "Shared with the thread",
    ] {
        assert!(rig.has(Role::Label, label), "{label}");
    }
    assert_eq!(rig.value(Role::Label, "agree selection"), "No selection");
    assert_eq!(
        rig.value(Role::TextInput, "count (required)"),
        "2",
        "the default"
    );
    assert!(form.answers(&rig.d.c.w).is_err());
    assert_eq!(rig.value(Role::Label, "Answer validation"), "");
    assert!(form.submit(rig.w()).is_none());
    rig.pump();
    assert!(!rig.value(Role::Label, "Answer validation").is_empty());
    rig.set_value(Role::TextInput, "Name (required)", "Edited name");
    rig.click(Role::Button, "No");
    rig.click(Role::Button, "left");
    rig.click(Role::Button, "right");
    rig.click(Role::Button, "left");
    assert_eq!(rig.value(Role::Label, "agree selection"), "Selected: No");
    assert_eq!(rig.value(Role::Label, "Answer validation"), "");
    assert_eq!(
        rig.value(Role::Label, "choices selection"),
        "Selected: right"
    );
    assert_eq!(
        form.answers(&rig.d.c.w).unwrap(),
        r#"{"name":"Edited name","count":2,"agree":false,"choices":["right"]}"#
    );
    let line = rig
        .d
        .node_rect(rig.find(Role::Label, "agree selection"))
        .unwrap();
    let mut clears: Vec<(f32, _)> = rig
        .find_all(Role::Button, "Clear selection")
        .into_iter()
        .filter_map(|n| rig.d.node_rect(n).map(|r| (r[1], n)))
        .filter(|(y, _)| *y > line[1])
        .collect();
    clears.sort_by(|a, b| a.0.total_cmp(&b.0));
    rig.click_node(clears[0].1);
    assert_eq!(
        rig.value(Role::Label, "Answer validation"),
        "Answer the required field agree."
    );
    assert_eq!(
        form.answers(&rig.d.c.w).unwrap_err(),
        "Answer the required field agree."
    );
    rig.set_value(Role::TextInput, "count (required)", "two");
    assert_eq!(
        rig.value(Role::Label, "Answer validation"),
        "Enter a number for count."
    );
    assert_eq!(
        form.answers(&rig.d.c.w).unwrap_err(),
        "Enter a number for count."
    );
    let w = rig.w();
    let root = w.items[&HOST].root;
    assert_eq!(
        controls::question_form(w, root, r#"{"type":"object","properties":{}}"#, None).unwrap_err(),
        "Use 1–32 question fields."
    );
}

/// Two zones: UTC, and one whose 01:30 occurs twice.
struct Fold;
impl schedule::Zones for Fold {
    fn local_zone(&self) -> Option<String> {
        Some("Test/Fold".into())
    }
    fn today(&self, _zone: &str) -> String {
        "2026-11-01".into()
    }
    fn civil_instants(&self, date: &str, time: &str, zone: &str) -> Result<Vec<String>, String> {
        match (zone, time) {
            ("Test/Fold", "01:30") => Ok(vec![
                format!("{date}T01:30:00-04:00"),
                format!("{date}T01:30:00-05:00"),
            ]),
            ("Test/Fold", "02:30") => {
                Err("This local time does not exist in the selected timezone".into())
            }
            ("Test/Fold" | "UTC", _) => schedule::UtcOnly.civil_instants(date, time, "UTC"),
            _ => Err("Unknown IANA timezone".into()),
        }
    }
    fn in_zone(&self, instant: &str, zone: &str) -> Option<(String, String)> {
        schedule::UtcOnly.in_zone(instant, if zone == "Test/Fold" { "UTC" } else { zone })
    }
    fn known(&self, zone: &str) -> bool {
        matches!(zone, "UTC" | "Test/Fold")
    }
}

#[test]
fn se_the_editor_sets_dates_instants_and_folded_times() {
    let mut rig = Rig::new([1280.0, 800.0]);
    let target = Rc::new(Cell::new(lince_content::rows::NIL));
    let t = target.clone();
    host(&mut rig, 300.0, move |w, col| {
        let prop = w.node(
            col,
            lince_content::rows::NodeKind::Box,
            LayoutStyle::row()
                .w(Sizing::Fixed(240.0))
                .h(Sizing::Fixed(32.0))
                .clip(),
            Visual::NONE,
        );
        let f = look::input(
            w,
            prop,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            "Start date",
            "2026-10-08",
            64,
        );
        t.set(f);
        controls::schedule_button(w, col, ScheduleTarget::Field(f));
    });
    let field = target.get();
    rig.click(Role::Button, "Date / time");
    assert_eq!(rig.popups().len(), 1);
    assert!(rig.has(Role::Label, "Scheduled time"));
    assert_eq!(
        rig.value(Role::TextInput, "Date (YYYY-MM-DD)"),
        "2026-10-08"
    );
    assert_eq!(
        rig.value(
            Role::TextInput,
            "Time (HH:MM, optional seconds; blank for all day)"
        ),
        ""
    );
    assert_eq!(rig.value(Role::TextInput, "IANA timezone"), "UTC");
    assert_eq!(
        rig.value(Role::Label, "Scheduled time status"),
        "Device timezone unavailable; using UTC."
    );
    let pb = rig.item_box(rig.popups()[0]).unwrap();
    assert!(pb[3] > 300.0, "{pb:?}");
    rig.click(Role::Button, "Date / time");
    assert!(rig.popups().is_empty());
    assert_eq!(rig.d.c.w.field_text(field), Some("2026-10-08"));
    rig.click(Role::Button, "Date / time");
    assert_eq!(rig.popups().len(), 1);
    rig.set_value(Role::TextInput, "Date (YYYY-MM-DD)", "2026-10-9");
    rig.click(Role::Button, "Apply");
    assert_eq!(
        rig.value(Role::Label, "Scheduled time status"),
        "Enter an exact YYYY-MM-DD date"
    );
    rig.set_value(Role::TextInput, "Date (YYYY-MM-DD)", "2026-10-09");
    rig.click(Role::Button, "Apply");
    assert!(rig.popups().is_empty());
    assert_eq!(rig.d.c.w.field_text(field), Some("2026-10-09"));
    rig.click(Role::Button, "Date / time");
    rig.set_value(
        Role::TextInput,
        "Time (HH:MM, optional seconds; blank for all day)",
        "12:30",
    );
    rig.click(Role::Button, "Apply");
    assert_eq!(
        rig.d.c.w.field_text(field),
        Some("2026-10-09T12:30:00+00:00")
    );
    rig.click(Role::Button, "Date / time");
    assert_eq!(
        rig.value(
            Role::TextInput,
            "Time (HH:MM, optional seconds; blank for all day)"
        ),
        "12:30:00"
    );
    rig.click(Role::Button, "All day");
    assert_eq!(rig.d.c.w.field_text(field), Some("2026-10-09"));
    rig.click(Role::Button, "Date / time");
    rig.click(Role::Button, "Close");
    assert_eq!(rig.d.c.w.field_text(field), Some("2026-10-09"));
    rig.click(Role::Button, "Date / time");
    rig.click(Role::Button, "Clear");
    assert_eq!(rig.d.c.w.field_text(field), Some(""));
    schedule::set_zones(Rc::new(Fold));
    rig.click(Role::Button, "Date / time");
    assert_eq!(rig.value(Role::TextInput, "IANA timezone"), "Test/Fold");
    assert_eq!(
        rig.value(Role::TextInput, "Date (YYYY-MM-DD)"),
        "2026-11-01",
        "an empty field starts today"
    );
    rig.set_value(
        Role::TextInput,
        "Time (HH:MM, optional seconds; blank for all day)",
        "02:30",
    );
    rig.click(Role::Button, "Apply");
    assert_eq!(
        rig.value(Role::Label, "Scheduled time status"),
        "This local time does not exist in the selected timezone"
    );
    rig.set_value(
        Role::TextInput,
        "Time (HH:MM, optional seconds; blank for all day)",
        "01:30",
    );
    rig.click(Role::Button, "Apply");
    assert_eq!(
        rig.value(Role::Label, "Scheduled time status"),
        "This time occurs twice. Choose its timezone offset:"
    );
    rig.click(Role::Button, "2026-11-01T01:30:00-05:00");
    assert_eq!(
        rig.d.c.w.field_text(field),
        Some("2026-11-01T01:30:00-05:00")
    );
    rig.click(Role::Button, "Date / time");
    rig.set_value(Role::TextInput, "IANA timezone", "Mars/Olympus");
    rig.click(Role::Button, "Show saved time in this zone");
    assert_eq!(
        rig.value(Role::Label, "Scheduled time status"),
        "Enter a valid IANA timezone"
    );
    rig.set_value(Role::TextInput, "IANA timezone", "UTC");
    rig.click(Role::Button, "Show saved time in this zone");
    assert_eq!(
        rig.value(Role::Label, "Scheduled time status"),
        "Showing the saved instant in the selected zone"
    );
    assert_eq!(
        rig.value(
            Role::TextInput,
            "Time (HH:MM, optional seconds; blank for all day)"
        ),
        "06:30:00"
    );
    schedule::set_zones(Rc::new(schedule::UtcOnly));
}

#[test]
fn se_a_records_date_is_an_edit_confirmed_or_refused_by_the_backend() {
    let mut rig = Rig::new([1280.0, 800.0]);
    let due = common::field("due_date");
    host(&mut rig, 300.0, move |w, col| {
        w.subscribe(
            9,
            Arc::from("fixture"),
            lince_content::bus::SubDemand {
                live: true,
                window: 0..u32::MAX,
                fields: Arc::from(vec![due]),
                keys_only: false,
            },
        );
        controls::schedule_button(
            w,
            col,
            ScheduleTarget::Cell {
                record: 42,
                field: due,
            },
        );
    });
    common::snapshot(
        &mut rig.d,
        9,
        1,
        vec![common::row(
            42,
            &[("due_date", Value::Text("2026-10-08".into()))],
        )],
    );
    rig.pump();
    rig.click(Role::Button, "Date / time");
    assert_eq!(
        rig.value(Role::TextInput, "Date (YYYY-MM-DD)"),
        "2026-10-08"
    );
    rig.set_value(Role::TextInput, "Date (YYYY-MM-DD)", "2026-10-12");
    rig.click(Role::Button, "Apply");
    assert_eq!(
        rig.d.c.w.store.peek(42, due),
        Value::Text("2026-10-12".into())
    );
    assert_eq!(rig.value(Role::Label, "Scheduled time status"), "Saving…");
    let id = common::last_mutation(&rig);
    receipt(
        &mut rig.d,
        2,
        id,
        Some("Wait for this Record's dates to finish saving"),
    );
    rig.pump();
    assert_eq!(
        rig.value(Role::Label, "Scheduled time status"),
        "Time was not saved. Wait for this Record's dates to finish saving"
    );
    assert_eq!(rig.popups().len(), 1);
    assert_eq!(
        rig.value(Role::TextInput, "Date (YYYY-MM-DD)"),
        "2026-10-12",
        "a refusal keeps the draft for retry"
    );
    assert_eq!(
        rig.d.c.w.store.peek(42, due),
        Value::Text("2026-10-08".into()),
        "the refused edit rolls back the Record"
    );
    rig.click(Role::Button, "Apply");
    let id = common::last_mutation(&rig);
    receipt(&mut rig.d, 3, id, None);
    rig.pump();
    assert!(rig.popups().is_empty());
}
