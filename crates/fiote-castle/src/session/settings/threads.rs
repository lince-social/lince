//! Threads (Fiote.md "Threads"): what a new thread starts with, and what others see. These are
//! the person's defaults; the frame keeps them with the placement.
use super::Panel;
use super::fiotes::dashboard;
use super::parts::{array, line, note, scroll, section, switch, text, title};
use lince_content::{reactive::RtExt, rows::NodeIdx, world::World};
use lince_controls::{dropdown, look};
use serde_json::{Value, json};
use std::{rc::Rc, sync::Arc};

/// One default: `key` takes one of `choices` (stored value, words), the first unless set.
fn choice(
    p: &Rc<Panel>,
    w: &mut World,
    parent: NodeIdx,
    caption: &str,
    key: &'static str,
    choices: &'static [(&'static str, &'static str)],
) {
    let value = line(w, parent, caption);
    let names: Vec<Arc<str>> = choices.iter().map(|(_, n)| Arc::from(*n)).collect();
    let defaults = p.defaults;
    let panel = p.clone();
    dropdown::dropdown(
        w,
        value,
        dropdown::DropdownDef {
            name: caption,
            placeholder: choices[0].1,
        },
        move |_| names.clone(),
        move |w| {
            let now = w.get(defaults);
            Some(
                choices
                    .iter()
                    .position(|(v, _)| now[key] == *v)
                    .unwrap_or(0),
            )
        },
        move |w, i| {
            if let Some((v, _)) = choices.get(i) {
                set(w, defaults, key, (*v).into());
                panel.sync_routing(w);
            }
        },
    );
}

fn set(w: &mut World, defaults: lince_content::reactive::Signal<Value>, key: &str, value: Value) {
    let mut now = w.peek(defaults).unwrap_or(Value::Null);
    if !now.is_object() {
        now = json!({});
    }
    now[key] = value;
    w.set(defaults, now);
}

/// One switch per Fiote: whether a new thread includes it.
fn fixed_list(p: &Rc<Panel>, w: &mut World, value: NodeIdx, all: Vec<(String, String)>) {
    if all.is_empty() {
        note(w, value, "No Fiote to choose yet.");
    }
    for (record, title) in all {
        let name = if title.is_empty() {
            record.clone()
        } else {
            title
        };
        let (on, r) = (p.defaults, record.clone());
        let (flip, s) = (p.defaults, record);
        switch(
            w,
            value,
            &name,
            move |w| {
                array(&w.get(on)["include_list"])
                    .iter()
                    .any(|x| x == r.as_str())
            },
            move |w| {
                let now = w.peek(flip).unwrap_or(Value::Null);
                let mut list: Vec<Value> = array(&now["include_list"]).to_vec();
                if let Some(at) = list.iter().position(|x| x == s.as_str()) {
                    list.remove(at);
                } else {
                    list.push(s.clone().into());
                }
                set(w, flip, "include_list", list.into());
            },
        );
    }
}

pub(super) fn show(p: &Rc<Panel>, w: &mut World, page: NodeIdx) {
    let body = scroll(w, page);
    title(w, body, "Threads");
    let s = section(w, body, "New threads");
    choice(
        p,
        w,
        s,
        "Include",
        "include",
        &[
            ("last", "Who I last wrote to here"),
            ("list", "A fixed list"),
            ("nobody", "Nobody"),
        ],
    );
    let fixed = look::column(w, s, 4.);
    let defaults = p.defaults;
    let listed = w.memo(move |w| w.get(defaults)["include"] == "list");
    let panel = p.clone();
    w.effect(move |w| {
        if !w.read(listed) {
            return;
        }
        w.untrack(|w| {
            dashboard(&panel, w);
            let value = line(w, fixed, "Fixed list");
            let list = panel.settings.list;
            // Only names and records: a Fiote starting a reply draws nothing again.
            let fiotes = w.memo(move |w| {
                w.get(list)
                    .map(|s| {
                        array(&s.visible["fiotes"])
                            .iter()
                            .map(|f| (text(f, "record").to_owned(), text(f, "title").to_owned()))
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default()
            });
            let panel = panel.clone();
            w.effect(move |w| {
                let all = w.read(fiotes);
                w.untrack(|w| fixed_list(&panel, w, value, all));
            });
        });
    });
    choice(
        p,
        w,
        s,
        "Model",
        "model",
        &[
            ("own", "Each Fiote's own"),
            ("last", "The last one I chose"),
        ],
    );
    choice(
        p,
        w,
        s,
        "When I choose Automatic",
        "automatic",
        &[
            ("hierarchy", "Lince hierarchy routes it"),
            ("local", "A local model decides"),
        ],
    );
    let local = look::column(w, s, 4.);
    let decides = w.memo(move |w| w.get(defaults)["automatic"] == "local");
    let panel = p.clone();
    w.effect(move |w| {
        if !w.read(decides) {
            return;
        }
        w.untrack(|w| crate::session::voice::decision(&panel, w, local));
    });
    let s = section(w, body, "What others see");
    let value = line(w, s, "Writing");
    let (on, off) = (p.defaults, p.defaults);
    switch(
        w,
        value,
        "Show others when I'm writing",
        move |w| w.get(on)["writing"] != false,
        move |w| {
            let shown = w.peek(off).unwrap_or(Value::Null)["writing"] != false;
            set(w, off, "writing", (!shown).into());
        },
    );
    note(
        w,
        value,
        "Others in a thread see that you are writing, never what.",
    );
}
