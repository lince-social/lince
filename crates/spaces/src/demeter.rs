//! Content controls for the meal planner. The Program supplies the plan and the Cell actions.
//!
//! The Castle as it was: its title, a row of the four pages, the page (scrolling), a row of the
//! plan's actions (Save, Save and solve, Refresh, the sources, the licences), the licences when
//! open and the status line.
use crate::parts;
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
    Button {
        text: String,
        op: A,
        selected: bool,
    },
    Field {
        key: String,
        caption: String,
        value: String,
    },
    /// Controls side by side.
    Row(Vec<Control<A>>),
}

impl<A> Control<A> {
    /// This control and the controls of its row, in order.
    pub fn each(&self, f: &mut impl FnMut(&Control<A>)) {
        f(self);
        if let Control::Row(controls) = self {
            controls.iter().for_each(|c| c.each(f));
        }
    }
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

/// The Castle's parts: the pages' buttons and the page, lists the Program keeps current; the
/// plan's actions; the libraries' credits.
pub struct Parts<A> {
    pub pages: Controls<A>,
    pub body: Controls<A>,
    pub actions: Vec<Control<A>>,
    pub credits: &'static [(&'static str, &'static str, &'static str)],
}

fn caption(w: &mut World, parent: NodeIdx, text: &str) -> NodeIdx {
    look::paragraph(w, parent, parts::CAPTION, look::INK, text)
}

/// A caption over a one-line input.
fn field(w: &mut World, parent: NodeIdx, name: &str, value: &str) -> (NodeIdx, NodeIdx) {
    let column = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.)).gap(8.),
        Visual::NONE,
    );
    let input = parts::field(w, column, name, value, 4096);
    (column, input)
}

fn control<A: Clone + PartialEq + 'static>(
    w: &mut World,
    parent: NodeIdx,
    control: &Control<A>,
    fields: &Fields,
    press: &Buttons<A>,
    edited: &Edited,
) -> NodeIdx {
    match control {
        Control::Label(text) => caption(w, parent, text),
        Control::Button { text, op, selected } => {
            let press = press.clone();
            let op = op.clone();
            let column = w.styles.l_src(w.rows.lstyle[parent as usize]).dir
                == lince_content::style::Dir::Column;
            let row = if column {
                parts::row(w, parent)
            } else {
                parent
            };
            let b = parts::button(w, row, text, *selected, move |w| press(w, op.clone()));
            if column { row } else { b }
        }
        Control::Row(controls) => {
            let r = parts::row(w, parent);
            for c in controls {
                self::control(w, r, c, fields, press, edited);
            }
            r
        }
        Control::Field {
            key,
            caption,
            value,
        } => {
            let (column, node) = field(w, parent, caption, value);
            let key = key.clone();
            fields
                .0
                .borrow_mut()
                .insert(key.clone(), (node, value.clone()));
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
                if let Some((value, _)) = w.field_value(node)
                    && value != last
                {
                    last = value;
                    w.untrack(|w| edited(w));
                }
            });
            column
        }
    }
}

fn section<A: Clone + PartialEq + 'static>(
    w: &mut World,
    parent: NodeIdx,
    contents: Controls<A>,
    fields: Fields,
    press: Buttons<A>,
    edited: Edited,
) {
    look::keyed(
        w,
        parent,
        move |w| {
            let controls = contents(w);
            let mut keyed: Vec<(usize, Control<A>)> = Vec::with_capacity(controls.len());
            for c in controls {
                let n = keyed.iter().filter(|(_, k)| *k == c).count();
                keyed.push((n, c));
            }
            keyed
        },
        move |w, parent, (_, c)| control(w, parent, c, &fields, &press, &edited),
    );
}

pub fn panel<A: Clone + PartialEq + 'static>(
    w: &mut World,
    root: NodeIdx,
    note: Signal<Arc<str>>,
    fields: Fields,
    parts: Parts<A>,
    press: Buttons<A>,
    edited: Edited,
) {
    let frame = look::frame(w, root, "Demeter — meal preparation");
    let pages = parts::row(w, frame);
    section(
        w,
        pages,
        parts.pages,
        fields.clone(),
        press.clone(),
        edited.clone(),
    );
    let body = w.node(
        frame,
        NodeKind::Scroll,
        LayoutStyle::column()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fill(1.))
            .scroll_y()
            .gap(8.),
        Visual::NONE,
    );
    section(
        w,
        body,
        parts.body,
        fields.clone(),
        press.clone(),
        edited.clone(),
    );
    let foot = look::column(w, frame, 0.);
    let actions = parts::row(w, foot);
    for c in &parts.actions {
        control(w, actions, c, &fields, &press, &edited);
    }
    crate::parts::credits(w, actions, foot, parts.credits);
    let status = w.bound_label(
        frame,
        LayoutStyle::default().w(Sizing::Fill(1.)),
        look::text(parts::CAPTION, look::INK),
        move |w| w.get(note),
    );
    w.semantics(
        status,
        lince_content::rows::Semantics {
            role: lince_content::rows::Role::Label,
            name: Some("Demeter status".into()),
            live: Some(lince_content::rows::Live::Polite),
            ..Default::default()
        },
    );
}
