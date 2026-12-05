//! Native editable Laboratory forms with one accepted document per placed item.
//! Reducers return a complete candidate. A failed preview/edit leaves the saved source intact.
use lince_content::{
    reactive::RtExt,
    rows::NodeKind,
    style::{LayoutStyle, Sizing, Visual},
    vocab::ItemId,
    world::World,
};
use lince_controls::look;
use lince_scene::{Pid, Text, Value};
use std::{cell::RefCell, rc::Rc, sync::Arc};
pub(crate) struct Form {
    pub initial: &'static str,
    pub fields: &'static [(&'static str, &'static str)],
    pub actions: &'static [&'static str],
    pub describe: fn(&str) -> Result<String, String>,
    pub edit: fn(&str, &str, &[String]) -> Result<(String, String), String>,
}
pub(crate) fn open(
    w: &mut World,
    item: ItemId,
    title: &str,
    settings: &[(Text, Value)],
    pid: Pid,
    form: &'static Form,
) {
    const KEY: &str = "document";
    let source = settings
        .iter()
        .find_map(|(k, v)| match v {
            Value::Text(text) if &**k == KEY => Some(text.to_string()),
            _ => None,
        })
        .unwrap_or_else(|| form.initial.to_owned());
    let source = Rc::new(RefCell::new(source));
    let saved = source.clone();
    crate::saving::watch(
        w,
        item,
        pid,
        settings,
        Rc::new(move |_, _| {
            vec![(
                Text::from(KEY),
                Value::Text(Text::from(saved.borrow().as_str())),
            )]
        }),
    );
    let title_owned = title.to_owned();
    w.add_item(
        item,
        title,
        Rc::new(move |w, _, root| {
            let frame = look::castle_frame(w, root, &title_owned);
            let body = w.node(
                frame,
                NodeKind::Scroll,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.))
                    .h(Sizing::Fill(1.))
                    .gap(6.)
                    .scroll_y(),
                Visual::NONE,
            );
            let report = w.signal(Arc::<str>::from(
                (form.describe)(&source.borrow()).unwrap_or_else(|e| e),
            ));
            if !w.is_inert(item) {
                let mut inputs = Vec::new();
                for &(label, initial) in form.fields {
                    let row = look::row(w, body, 6.);
                    look::label(w, row, look::BODY, look::INK, label);
                    inputs.push(look::input(
                        w,
                        row,
                        LayoutStyle::default().w(Sizing::Fill(1.)),
                        label,
                        initial,
                        4096,
                    ));
                }
                let inputs = Rc::new(inputs);
                let row = look::wrap_row(w, body);
                for &action in form.actions {
                    let source = source.clone();
                    let inputs = inputs.clone();
                    look::button(w, row, action, move |w| {
                        let values = inputs
                            .iter()
                            .map(|&f| look::field_text(w, f))
                            .collect::<Vec<_>>();
                        let candidate = (form.edit)(&source.borrow(), action, &values);
                        let message = match candidate {
                            Ok((next, output)) => {
                                *source.borrow_mut() = next;
                                output
                            }
                            Err(e) => format!("Edit refused · {e}"),
                        };
                        w.set(report, Arc::from(message));
                    });
                }
            }
            w.effect(move |w| {
                let output = w.get(report);
                w.untrack(|w| {
                    for line in output.lines() {
                        look::paragraph(w, body, look::BODY, look::INK, line);
                    }
                });
            });
        }),
    );
}
