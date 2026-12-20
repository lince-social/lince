//! Project-bound operator forms. Reading saved results never opens a device.
use super::{Session, forms};
use crate::driver::ailuros_project::{Castle, group, project};
use lince_content::{reactive::RtExt, rows::NodeIdx, world::World};
use lince_controls::look;
use std::{rc::Rc, sync::Arc};

pub(crate) fn section(
    w: &mut World,
    parent: NodeIdx,
    view: &Rc<Castle>,
    title: &'static str,
    draw: impl Fn(&mut World, NodeIdx, &Rc<Castle>) + 'static,
) {
    let host = look::column(w, parent, look::CASTLE_GAP);
    let show = w.signal(false);
    look::button(w, host, title, move |w| {
        let open = w.get(show);
        w.set(show, !open)
    });
    let body = look::column(w, host, look::CASTLE_GAP);
    let built = view.clone();
    look::keyed(
        w,
        body,
        move |w| vec![w.get(show)],
        move |w, parent, shown| {
            if *shown {
                let panel = group(w, parent, title);
                draw(w, panel, &built);
                panel
            } else {
                look::column(w, parent, 0.)
            }
        },
    );
}
pub(crate) fn fields<const N: usize>(
    w: &mut World,
    body: NodeIdx,
    items: [(&str, &str, f32); N],
) -> [NodeIdx; N] {
    let row = look::wrap_row(w, body);
    items.map(|(label, v, width)| forms::input(w, row, label, v, width))
}
pub(crate) fn string(w: &mut World, id: NodeIdx) -> String {
    // Track changes in status labels and drawings as well as the project revision.
    w.field_value(id)
        .map(|(text, _)| text.trim().to_owned())
        .unwrap_or_default()
}
pub(crate) fn values<const N: usize>(w: &mut World, ids: [NodeIdx; N]) -> [String; N] {
    ids.map(|id| string(w, id))
}
pub(crate) fn action(
    w: &mut World,
    row: NodeIdx,
    v: &Rc<Castle>,
    title: &'static str,
    act: impl Fn(&mut World, &mut Session) -> Result<String, String> + 'static,
) {
    let v = v.clone();
    look::button(w, row, title, move |w| {
        let Some(shared) = v.shared(w) else {
            return v.say(w, "Open a project first.");
        };
        let result = act(w, &mut shared.session.borrow_mut());
        match result {
            Ok(note) => {
                *shared.work.contents.borrow_mut() =
                    project::staged_contents(&shared.session.borrow());
                shared.changed(w);
                v.say(w, note)
            }
            Err(e) => v.say(w, e),
        }
    });
}
pub(crate) fn show(
    w: &mut World,
    body: NodeIdx,
    v: &Rc<Castle>,
    title: &'static str,
    read: impl Fn(&mut World, &Session) -> Result<String, String> + 'static,
) {
    let v = v.clone();
    look::status(w, body, title, move |w| {
        let Some(shared) = v.shared(w) else {
            return Arc::from("Open a project first.");
        };
        let _ = w.get(shared.turn);
        let result = read(w, &shared.session.borrow());
        Arc::from(result.unwrap_or_else(|e| e))
    });
}
