//! Choosing the recordings an Area plays at its boundary.
use crate::{Library, Request, request};
use lince_content::{reactive::{RtExt, Signal}, rows::NodeIdx, runs::RunState, style::{LayoutStyle, Sizing}, vocab::ItemId, world::World};
use lince_controls::look;
use std::{rc::Rc, sync::Arc};

#[derive(Clone, PartialEq)]
pub struct Sounds { pub enter: Arc<str>, pub leave: Arc<str>, pub gain: f32 }
impl Default for Sounds { fn default() -> Self { Self { enter: "".into(), leave: "".into(), gain: 0.7 } } }

pub fn controls(w: &mut World, parent: NodeIdx, item: ItemId, state: Signal<Sounds>) {
    let paths: Signal<Vec<String>> = w.signal(Vec::new());
    let note: Signal<Arc<str>> = w.signal("".into());
    let refresh = Rc::new(move |w: &mut World| {
        let id = request(w, item, Request::Library);
        w.on_run_end(id, move |w, end| {
            if w.rt.signal_alive(paths.id) {
                if let Some(list) = end.reply().and_then(|r| r.get::<Library>()) { w.set(paths, list.paths.clone()); }
                if let RunState::Failed(e) = end { w.set(note, e.clone()); }
            }
            w.forget_run(id);
        });
    });
    (refresh)(w);
    look::heading(w, parent, "Boundary sounds");
    look::button(w, parent, "Refresh recordings", move |w| refresh(w));
    for enter in [true, false] {
        let name = if enter { "Enter" } else { "Leave" };
        look::status(w, parent, name, move |w| {
            let s = w.get(state);
            let path = if enter { s.enter } else { s.leave };
            format!("{name} · {}", if path.is_empty() { "Silent" } else { &path }).into()
        });
        let row = look::row(w, parent, 4.);
        look::button(w, row, "Silence", move |w| {
            let mut s = w.get(state); if enter { s.enter = "".into() } else { s.leave = "".into() } w.set(state, s);
        });
        look::button(w, row, "Preview", move |w| {
            let s = w.get(state);
            let path = if enter { s.enter } else { s.leave };
            if !path.is_empty() { preview(w, item, &path, s.gain, note); }
        });
        let find = look::input(w, parent, LayoutStyle::default().w(Sizing::Fill(1.)), "Find a recording", "", 180);
        let list = look::column(w, parent, 2.);
        look::keyed(w, list, move |w| {
            let q = w.field_value(find).map(|(t, _)| t.trim().to_ascii_lowercase()).unwrap_or_default();
            w.get(paths).into_iter().filter(|p| p.to_ascii_lowercase().contains(&q)).take(8).collect()
        }, move |w, list, path: &String| {
            let chosen = Arc::<str>::from(path.as_str());
            look::button(w, list, path, move |w| {
                let mut s = w.get(state);
                if enter { s.enter = chosen.clone(); } else { s.leave = chosen.clone(); }
                w.set(state, s);
            })
        });
    }
    let row = look::row(w, parent, 4.);
    look::status(w, row, "Volume", move |w| format!("Volume {:.0}%", w.get(state).gain * 100.).into());
    for (label, delta) in [("Quieter", -0.1), ("Louder", 0.1)] {
        look::button(w, row, label, move |w| { let mut s = w.get(state); s.gain = (s.gain + delta).clamp(0., 1.); w.set(state, s); });
    }
    look::status(w, parent, "Boundary sound status", move |w| w.get(note));
}

pub fn preview(w: &mut World, item: ItemId, path: &str, gain: f32, note: Signal<Arc<str>>) {
    let id = request(w, item, Request::Preview { path: path.to_owned(), gain, effects: None });
    w.on_run_end(id, move |w, end| {
        if let RunState::Failed(e) = end && w.rt.signal_alive(note.id) { w.set(note, e.clone()); }
        w.forget_run(id);
    });
}
