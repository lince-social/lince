//! Files through the interface's picker as components ask for it (`05u` #40, stage DS-42): the
//! request, the picker's session, the answer, a cancel, and `hit_flags::PICK` only on an open
//! picker.

use lince_content::files::{PickerAsk, CANCELLED, NO_PICKER};
use lince_content::harness::{headless_content, StageDouble};
use lince_content::reactive::RtExt;
use lince_content::rows::{Action, Handlers, NodeKind, Role, Semantics};
use lince_content::style::{rgba, LayoutStyle, Sizing, TextStyle, Visual};
use lince_content::text::face_from_bytes;
use lince_content::vocab::{FileGrant, FileMode, FileScope};
use lince_content::world::{ShellEvent, World};
use lince_wire::{hit_flags, FontDb, ItemId, Lod, ShellRequest, UiEvent};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

const LATO: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../institute/assets/fonts/Lato/Lato-Regular.ttf"));

fn double() -> StageDouble {
    let mut db = FontDb::default();
    db.push(face_from_bytes(Arc::new(LATO.to_vec()), 0).unwrap());
    let (c, block) = headless_content(Arc::new(db)).unwrap();
    StageDouble::new(c, block, [1280.0, 800.0])
}

fn ink() -> TextStyle {
    TextStyle { face: 0, size: 14.0, line_height: 1.3, colour: rgba(20, 22, 28, 255) }
}

const EDITOR: ItemId = 2;
const PICKER: ItemId = 900;

type Heard = Rc<RefCell<Vec<ShellEvent>>>;

/// An item titled "Code editor" whose button asks for a file to read and write; what the shell
/// tells tools about files is kept in `heard`. `inside` notes whether an answer arrived while the
/// button's own handler ran.
fn editor(d: &mut StageDouble, heard: &Heard, inside: &Rc<RefCell<bool>>) {
    let flag = inside.clone();
    d.w().add_item(EDITOR, "Code editor", Rc::new(move |w: &mut World, item, root| {
        let col = w.node(root, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)).pad(8.0), Visual::NONE);
        let b = w.label(col, LayoutStyle::default().pad(4.0), ink(), "Open file");
        w.semantics(b, Semantics { role: Role::Button, ..Default::default() });
        let inside = flag.clone();
        w.on_click(b, Action::Fn(Rc::new(move |w: &mut World, _| {
            *inside.borrow_mut() = true;
            w.pick_file(item, FileMode::ReadWrite, FileScope::File, false);
            *inside.borrow_mut() = false;
        })));
    }));
    let (h, inside) = (heard.clone(), inside.clone());
    let root = d.w().rt.root();
    d.w().within(root, |w| {
        w.on_shell(Rc::new(move |_: &mut World, ev: &ShellEvent| {
            assert!(!*inside.borrow(), "an answer never arrives inside the handler that asked");
            if matches!(ev, ShellEvent::FileGranted { .. } | ShellEvent::FileRefused { .. }) {
                h.borrow_mut().push(ev.clone());
            }
        }))
    });
    d.place(EDITOR, [0.0, 0.0], [300.0, 120.0], Lod::Live);
}

/// The picker element the opener makes: an "Open" control marked as a confirm control.
fn install_picker(d: &mut StageDouble, asks: &Rc<RefCell<Vec<PickerAsk>>>) {
    let asks = asks.clone();
    d.w().set_file_picker(Rc::new(move |w: &mut World, ask: &PickerAsk| {
        asks.borrow_mut().push(ask.clone());
        w.add_item(PICKER, "Files", Rc::new(|w: &mut World, _, root| {
            let open = w.label(root, LayoutStyle::default().pad(4.0), ink(), "Open");
            w.semantics(open, Semantics { role: Role::Button, ..Default::default() });
            w.rows.handlers.insert(open, Handlers { click: Some(Action::Fn(Rc::new(|_, _| {}))), pick: true, ..Default::default() });
        }));
        Some(PICKER)
    }));
}

/// The flags of the region under `p`.
fn flags_at(d: &StageDouble, p: [f32; 2]) -> u32 {
    d.hit(p).map_or(0, |h| h.4)
}

#[test]
fn a_component_asks_for_a_file_and_hears_the_grant() {
    let mut d = double();
    let (heard, inside, asks): (Heard, _, _) = (Rc::default(), Rc::new(RefCell::new(false)), Rc::new(RefCell::new(Vec::new())));
    editor(&mut d, &heard, &inside);
    install_picker(&mut d, &asks);
    d.pump();
    d.attach();
    d.click(Role::Button, "Open file").unwrap();
    // The opener heard who asks and for what; the Stage is told of the session.
    assert_eq!(asks.borrow().as_slice(), &[PickerAsk { requester: EDITOR, name: "Code editor".into(), mode: FileMode::ReadWrite, scope: FileScope::File }]);
    let told = d.shell.iter().any(|r| matches!(r, ShellRequest::FilePicker { picker: PICKER, requester: EDITOR, name, mode: FileMode::ReadWrite, scope: FileScope::File, keep: false } if name.as_ref() == "Code editor"));
    assert!(told, "{:?}", d.shell);
    // While the session is open, the picker's confirm control carries PICK.
    d.place(PICKER, [400.0, 0.0], [200.0, 100.0], Lod::Live);
    d.pump();
    assert_ne!(flags_at(&d, [405.0, 8.0]) & hit_flags::PICK, 0, "the open picker's Open control is a confirm control");
    // The user chose; the picker closes itself: no cancel, the Program answers.
    d.w().file_picked(PICKER, vec!["/home/someone/notes.txt".into()]);
    d.w().file_picker_closed(PICKER);
    d.pump();
    assert!(d.shell.iter().any(|r| matches!(r, ShellRequest::FilePicked { picker: PICKER, paths } if paths.len() == 1)));
    assert!(d.shell.iter().any(|r| matches!(r, ShellRequest::FilePickerClosed { picker: PICKER })));
    assert!(heard.borrow().is_empty(), "a choice is not a cancel: {:?}", heard.borrow());
    assert_eq!(flags_at(&d, [405.0, 8.0]) & hit_flags::PICK, 0, "a closed picker confirms nothing");
    let grant = FileGrant { source: "file:0123456789abcdef0123456789abcdef".into(), name: "notes.txt".into(), mode: FileMode::ReadWrite, scope: FileScope::File };
    d.send(UiEvent::FileGranted { item: EDITOR, grants: vec![grant.clone()] });
    d.pump();
    assert_eq!(heard.borrow().as_slice(), &[ShellEvent::FileGranted { item: EDITOR, grants: vec![grant] }]);
    d.send(UiEvent::FileRefused { item: EDITOR, reason: "not a file".into() });
    d.pump();
    assert_eq!(heard.borrow().last(), Some(&ShellEvent::FileRefused { item: EDITOR, reason: "not a file".into() }));
}

#[test]
fn a_picker_closed_without_a_choice_cancels_the_request() {
    let mut d = double();
    let (heard, inside, asks): (Heard, _, _) = (Rc::default(), Rc::new(RefCell::new(false)), Rc::new(RefCell::new(Vec::new())));
    editor(&mut d, &heard, &inside);
    install_picker(&mut d, &asks);
    d.pump();
    d.attach();
    d.click(Role::Button, "Open file").unwrap();
    d.w().file_picker_closed(PICKER);
    d.pump();
    assert_eq!(heard.borrow().as_slice(), &[ShellEvent::FileRefused { item: EDITOR, reason: CANCELLED.into() }]);
    // Asked again, then the picker element removed: cancelled too.
    d.click(Role::Button, "Open file").unwrap();
    d.w().remove(&[PICKER]);
    d.pump();
    assert_eq!(heard.borrow().len(), 2);
    assert_eq!(heard.borrow()[1], ShellEvent::FileRefused { item: EDITOR, reason: CANCELLED.into() });
}

#[test]
fn with_no_picker_the_request_is_refused_in_the_next_turn() {
    let mut d = double();
    let (heard, inside): (Heard, _) = (Rc::default(), Rc::new(RefCell::new(false)));
    editor(&mut d, &heard, &inside);
    d.pump();
    d.attach();
    d.click(Role::Button, "Open file").unwrap();
    d.pump();
    assert_eq!(heard.borrow().as_slice(), &[ShellEvent::FileRefused { item: EDITOR, reason: NO_PICKER.into() }]);
    assert!(!d.shell.iter().any(|r| matches!(r, ShellRequest::FilePicker { .. })), "the Stage hears of no session");
}

#[test]
fn pick_is_published_only_on_an_open_picker() {
    let mut d = double();
    // An ordinary element (a composition, a card) that marks a control as a picker's confirm.
    d.w().add_item(7, "Not a picker", Rc::new(|w: &mut World, _, root| {
        let b = w.label(root, LayoutStyle::default().pad(4.0), ink(), "Open");
        w.rows.handlers.insert(b, Handlers { click: Some(Action::Fn(Rc::new(|_, _| {}))), pick: true, ..Default::default() });
    }));
    d.place(7, [0.0, 0.0], [200.0, 100.0], Lod::Live);
    d.pump();
    let f = flags_at(&d, [5.0, 8.0]);
    assert_ne!(f & hit_flags::CLICK, 0, "the control is there: {f:#x}");
    assert_eq!(f & hit_flags::PICK, 0, "no PICK outside an open picker: {f:#x}");
}
