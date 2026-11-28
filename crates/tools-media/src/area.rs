//! Choosing the recordings an Area plays at its boundary.
use crate::practice::{self,Ticket,PlaybackStarted};
use crate::{Library, Request, request};
use lince_content::{reactive::{RtExt, Signal}, rows::NodeIdx, runs::RunState, style::{LayoutStyle, Sizing}, vocab::ItemId, world::World};
use lince_controls::look;
use std::{rc::Rc, sync::Arc};

#[derive(Clone, PartialEq)]
pub struct Sounds { pub enabled:bool, pub enter: Arc<str>, pub leave: Arc<str>, pub gain: f32 }
impl Default for Sounds { fn default() -> Self { Self { enabled:false, enter: "".into(), leave: "".into(), gain: 0.7 } } }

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
    look::bound_button(w,parent,"Enable boundary sounds",move|w|if w.get(state).enabled {"Disable boundary sounds"} else {"Enable boundary sounds"}.into(),move|w|{
        let mut sounds=w.get(state);let enable=!sounds.enabled;
        if enable && !w.operation_allowed(practice::ENABLE){return;}
        sounds.enabled=enable;w.set(state,sounds);
        if enable && let Some(ticket)=Ticket::for_item(w,item){ticket.report(w,practice::ENABLE);}
    });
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
        look::button(w, row, if enter {"Preview enter sound"} else {"Preview leave sound"}, move |w| {
            let s = w.get(state);
            let path = if enter { s.enter } else { s.leave };
            if s.enabled && !path.is_empty() && w.operation_allowed(practice::PREVIEW) {
                let ticket=(enter && path.as_ref()==practice::SAMPLE).then(||Ticket::for_item(w,item)).flatten();
                play(w,item,&path,s.gain,note,ticket);
            }
        });
        let find = look::input(w, parent, LayoutStyle::default().w(Sizing::Fill(1.)), "Find a recording", "", 180);
        let list = look::column(w, parent, 2.);
        look::keyed(w, list, move |w| {
            let q = w.field_value(find).map(|(t, _)| t.trim().to_ascii_lowercase()).unwrap_or_default();
            w.get(paths).into_iter().filter(|p| p.to_ascii_lowercase().contains(&q)).take(8).collect()
        }, move |w, list, path: &String| {
            let chosen = Arc::<str>::from(path.as_str());
            let label=format!("Assign {} sound · {path}",if enter {"enter"} else {"leave"});
            look::button(w, list, &label, move |w| {
                if !w.operation_allowed(practice::ASSIGN){return;}
                let mut s = w.get(state);
                if !s.enabled { w.set(note,"Enable boundary sounds first".into());return;}
                if (if enter { &s.enter }else{&s.leave })==&chosen{return;}
                if enter { s.enter = chosen.clone(); } else { s.leave = chosen.clone(); }
                w.set(state, s);
                if enter && chosen.as_ref()==practice::SAMPLE && let Some(ticket)=Ticket::for_item(w,item){ticket.report(w,practice::ASSIGN);}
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
    play(w,item,path,gain,note,None);
}
fn play(w:&mut World,item:ItemId,path:&str,gain:f32,note:Signal<Arc<str>>,ticket:Option<Ticket>){
    let id = request(w, item, Request::Preview { path: path.to_owned(), gain, effects: None });
    let reported = Rc::new(std::cell::Cell::new(false));
    let observer = ticket.clone().map(|ticket| {
        let reported = reported.clone();
        w.scope(|w| w.effect(move |w| {
            let playing = w.run_state(id)
                .and_then(|s| s.progress()?.partial.clone())
                .is_some_and(|r| r.get::<PlaybackStarted>().is_some());
            if playing && !reported.replace(true) {
                w.untrack(|w| ticket.report(w, practice::PREVIEW));
            }
        })).0
    });
    w.on_run_end(id, move |w, end| {
        if let Some(scope) = observer && w.rt.scope_alive(scope) { w.dispose(scope); }
        if !reported.get() && matches!(end,RunState::Done(Some(r)) if r.get::<PlaybackStarted>().is_some()) && let Some(ticket)=ticket {
            ticket.report(w,practice::PREVIEW);
        }
        if let RunState::Failed(e) = end && w.rt.signal_alive(note.id) { w.set(note, e.clone()); }
        w.forget_run(id);
    });
}
