use super::ItemControls;
use lince_component_hosts::ItemRecords;
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::vocab::Placed;
use lince_content::world::World;
use lince_controls::look::{self, BODY, INK, MUTED, SMALL};
use std::rc::Rc;
use std::sync::Arc;

pub struct Behaviors(pub fn(&mut World, NodeIdx, Placed));

pub const UID: &str = "Record UID";
pub const ATTACH: &str = "Attach Record properties";
pub const DETACH: &str = "Detach Record properties";
pub const OPEN: &str = "Open attached Record";
pub const UNAVAILABLE: &str = "Record properties are not available yet.";
pub const NEEDS_UID: &str = "Type a Record UID first.";
pub const NOT_ATTACHED: &str =
    "No Record is attached. Type a Record UID and attach it to show its properties here.";
pub const MAX_UID: usize = 128;

pub fn heading(uid: &str) -> String {
    format!("Record properties: {uid}")
}

pub fn kind_line(target: Placed) -> String {
    match target {
        Placed::Item(item) => format!("Element {item}"),
        Placed::Window(window) => format!("Program window {window}"),
    }
}

fn attach(
    w: &mut World,
    host: &ItemRecords,
    target: Placed,
    field: NodeIdx,
    status: Signal<Arc<str>>,
) {
    let uid = look::field_text(w, field);
    let said: Arc<str> = if uid.is_empty() {
        Arc::from(NEEDS_UID)
    } else {
        match (host.attach)(w, target, &uid) {
            Ok(()) => Arc::from(""),
            Err(why) => why,
        }
    };
    w.set(status, said);
}

pub fn page(w: &mut World, page: NodeIdx, t: &Rc<ItemControls>, target: Placed) {
    let m = t.model.clone();
    look::value_label(
        w,
        page,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        BODY,
        INK,
        "Selected item",
        move |w| m.placed_name(w, target),
    );
    look::label(w, page, SMALL, MUTED, &kind_line(target));
    if w.ext::<Behaviors>().is_some() {
        look::button(w, page, "Rules and models", |w| {
            if let Err(reason) = super::controls::open_behavior(w) {
                w.notices.push(reason.into());
            }
        });
    }
    let Some(host) = w.ext::<ItemRecords>() else {
        look::paragraph(w, page, SMALL, MUTED, UNAVAILABLE);
        return;
    };
    look::label(w, page, SMALL, MUTED, UID);
    let start = w
        .untrack(|w| (host.attached)(w, target))
        .unwrap_or_else(|| Arc::from(""));
    let field = look::input(
        w,
        page,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        UID,
        &start,
        MAX_UID,
    );
    let status: Signal<Arc<str>> = w.signal(Arc::from(""));
    let h = host.clone();
    look::on_submit(w, field, move |w| attach(w, &h, target, field, status));
    let h = host.clone();
    look::button(w, page, ATTACH, move |w| {
        attach(w, &h, target, field, status)
    });
    let h = host.clone();
    look::button(w, page, DETACH, move |w| {
        (h.detach)(w, target);
        w.set(status, Arc::from(""));
    });
    let h = host.clone();
    look::button(w, page, OPEN, move |w| (h.open)(w, target));
    look::status(w, page, "Record properties status", move |w| w.get(status));
    let holder = look::column(w, page, 4.0);
    w.effect(move |w| {
        let uid = (host.attached)(w, target);
        w.untrack(|w| match uid {
            Some(uid) => {
                look::label(w, holder, BODY, INK, &heading(&uid));
                (host.properties)(w, holder, target);
            }
            None => {
                look::paragraph(w, holder, SMALL, MUTED, NOT_ATTACHED);
            }
        });
    });
}
