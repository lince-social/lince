//! The host can address a real panel and hold one protected command for
//! local review. With no host attached every command runs as usual.
use lince_content::{rows::NodeIdx, vocab::ItemId, world::World};
use std::rc::Rc;

pub struct Mount<T>(pub fn(&mut World, ItemId, NodeIdx, &Rc<T>));
pub struct Review<T, R>(pub fn(&mut World, ItemId, &Rc<T>, R) -> Option<R>);

pub(crate) fn mount<T: 'static>(w: &mut World, id: ItemId, parent: NodeIdx, view: &Rc<T>) {
    if let Some(host) = w.ext::<Mount<T>>() {
        (host.0)(w, id, parent, view);
    }
}

pub(crate) fn review<T: 'static, R: 'static>(
    w: &mut World,
    id: ItemId,
    view: &Rc<T>,
    request: R,
) -> Option<R> {
    match w.ext::<Review<T, R>>() {
        Some(host) => (host.0)(w, id, view, request),
        None => Some(request),
    }
}
