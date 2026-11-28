//! Content controls for the meal planner. The Program supplies the plan and the Cell actions.
use lince_content::{
    reactive::{RtExt, Signal},
    rows::{NodeIdx, NodeKind},
    style::{LayoutStyle, Sizing, Visual},
    world::World,
};
use lince_controls::look;
use std::{cell::RefCell, collections::BTreeMap, rc::Rc, sync::Arc};

#[derive(Clone, PartialEq)]
pub enum Control<A> {
    Label(String),
    Button { text: String, op: A, selected: bool },
    Field { key: String, caption: String, value: String },
}

#[derive(Clone, Default)]
pub struct Fields(Rc<RefCell<BTreeMap<String, (NodeIdx, String)>>>);

impl Fields {
    pub fn values(&self, w: &World) -> (BTreeMap<String, String>, BTreeMap<String, String>) {
        let mut current = BTreeMap::new();
        let mut initial = BTreeMap::new();
        for (key, (node, original)) in self.0.borrow().iter() {
            if let Some(text) = w.field_text(*node) {
                initial.insert(key.clone(), original.clone());
                current.insert(key.clone(), text.to_owned());
            }
        }
        (current, initial)
    }
}

pub type Buttons<A> = Rc<dyn Fn(&mut World, A)>;
pub type Edited = Rc<dyn Fn(&mut World)>;
pub type Controls<A> = Rc<dyn Fn(&mut World) -> Vec<Control<A>>>;

fn section<A: Clone + PartialEq + 'static>(
    w: &mut World, parent: NodeIdx, contents: Controls<A>, fields: Fields,
    press: Buttons<A>, edited: Edited,
) {
    look::keyed(w, parent, move |w| contents(w).into_iter().enumerate().collect(),
        move |w, parent, (_, control)| match control {
            Control::Label(text) => look::paragraph(w, parent, look::BODY, look::INK, text),
            Control::Button { text, op, selected } => {
                let press = press.clone();
                let op = op.clone();
                let node = look::button(w, parent, text, move |w| press(w, op.clone()));
                if *selected {
                    let visual = Visual { fill: look::SELECTED, ..look::control_visual() };
                    w.set_visual(node, visual);
                }
                node
            }
            Control::Field { key, caption, value } => {
                let row = look::column(w, parent, 3.);
                look::label(w, row, look::SMALL, look::MUTED, caption);
                let node = look::input(w, row, LayoutStyle::default().w(Sizing::Fill(1.)), caption, value, 4096);
                let key = key.clone();
                fields.0.borrow_mut().insert(key.clone(), (node, value.clone()));
                let active = fields.clone();
                w.on_cleanup(move |_| {
                    let mut entries = active.0.borrow_mut();
                    if entries.get(&key).is_some_and(|(old, _)| *old == node) {
                        entries.remove(&key);
                    }
                });
                let mut last: Arc<str> = value.as_str().into();
                let edited = edited.clone();
                w.effect(move |w| {
                    if let Some((value, _)) = w.field_value(node) && value != last {
                        last = value;
                        w.untrack(|w| edited(w));
                    }
                });
                row
            }
        });
}

pub fn panel<A: Clone + PartialEq + 'static>(
    w: &mut World, root: NodeIdx, note: Signal<Arc<str>>, fields: Fields, toggle: A,
    side: Controls<A>, body: Controls<A>, press: Buttons<A>, edited: Edited,
) {
    let frame = w.node(root, NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.)).h(Sizing::Fill(1.)).pad(10.).gap(5.), Visual::NONE);
    look::heading(w, frame, "Demeter — meal preparation");
    let action = press.clone();
    look::button(w, frame, "Pages", move |w| action(w, toggle.clone()));
    let row = w.node(frame, NodeKind::Box, LayoutStyle::row().w(Sizing::Fill(1.)).h(Sizing::Fill(1.)).gap(6.), Visual::NONE);
    let sidebar = w.node(row, NodeKind::Scroll, LayoutStyle::column().w(Sizing::Fit).h(Sizing::Fill(1.)).scroll_y().gap(3.), Visual::NONE);
    let page = w.node(row, NodeKind::Scroll, LayoutStyle::column().w(Sizing::Fill(1.)).h(Sizing::Fill(1.)).scroll_y().gap(5.), Visual::NONE);
    section(w, sidebar, side, fields.clone(), press.clone(), edited.clone());
    section(w, page, body, fields, press, edited);
    look::status(w, frame, "Demeter status", move |w| w.get(note));
}
