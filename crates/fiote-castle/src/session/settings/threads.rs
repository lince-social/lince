use super::Panel;
use super::fiotes::dashboard;
use super::parts::{array, combo, line, note, only_when, scroll, section, text, title, toggle};
use lince_content::{reactive::RtExt, rows::NodeIdx, world::World};
use lince_controls::look;
use serde_json::{Value, json};
use std::{rc::Rc, sync::Arc};

fn choice(
    p: &Rc<Panel>,
    w: &mut World,
    parent: NodeIdx,
    caption: &str,
    key: &'static str,
    choices: &'static [(&'static str, &'static str)],
) -> NodeIdx {
    let value = line(w, parent, caption);
    let names: Vec<Arc<str>> = choices.iter().map(|(_, n)| Arc::from(*n)).collect();
    let defaults = p.defaults;
    let panel = p.clone();
    combo(
        w,
        value,
        caption,
        choices[0].1,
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
    value
}

pub(in crate::session) fn set(
    w: &mut World,
    defaults: lince_content::reactive::Signal<Value>,
    key: &str,
    value: Value,
) {
    let mut now = w.peek(defaults).unwrap_or(Value::Null);
    if !now.is_object() {
        now = json!({});
    }
    now[key] = value;
    w.set(defaults, now);
}

fn fixed_list(p: &Rc<Panel>, w: &mut World, value: NodeIdx, all: Vec<(String, String)>) {
    if all.is_empty() {
        note(w, value, "No Fiote to choose yet.");
    }
    let all = Rc::new(all);
    for (record, title) in all.iter().cloned() {
        let current = all.clone();
        let name = if title.is_empty() {
            record.clone()
        } else {
            title
        };
        let (on, r) = (p.defaults, record.clone());
        let (flip, s) = (p.defaults, record);
        toggle(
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
                list.retain(|id| current.iter().any(|(record, _)| id == record.as_str()));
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
    super::filter(
        p,
        w,
        s,
        "new threads include default automatic routing model reuse fiotes participants replies",
    );
    note(w, s, "These fill in New thread. Open threads never change.");
    let include = choice(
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
    let fixed = look::column(w, include, 0.);
    let defaults = p.defaults;
    let listed = w.memo(move |w| w.get(defaults)["include"] == "list");
    only_when(w, fixed, move |w| w.read(listed));
    let panel = p.clone();
    w.effect(move |w| {
        if !w.read(listed) {
            return;
        }
        w.untrack(|w| {
            dashboard(&panel, w);
            let value = fixed;
            let list = panel.settings.list;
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
    let automatic = choice(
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
    let local = look::column(w, automatic, 4.);
    let decides = w.memo(move |w| w.get(defaults)["automatic"] == "local");
    only_when(w, local, move |w| w.read(decides));
    let panel = p.clone();
    w.effect(move |w| {
        if !w.read(decides) {
            return;
        }
        w.untrack(|w| crate::session::voice::decision(&panel, w, local));
    });
    let s = section(w, body, "Status bar");
    super::filter(
        p,
        w,
        s,
        "status bar customize context model directory activity speed tokens git branch usage effort plan history",
    );
    let configure = w.signal(true);
    let configure_button = crate::session::plain(w, s, "Customize status bar", move |w| {
        let next = !w.peek(configure).unwrap_or(true);
        w.set(configure, next)
    });
    look::flat_choice(w, configure_button, move |w| w.get(configure));
    let fields = look::column(w, s, look::COLUMN_GAP);
    only_when(w, fields, move |w| w.get(configure));
    crate::session::status_bar::customize(p, w, fields);
    let defaults = p.defaults;
    crate::session::plain(w, fields, "Reset status bar", move |w| {
        let mut next = w.peek(defaults).unwrap_or_default();
        if let Some(map) = next.as_object_mut() {
            for key in [
                "show_directory",
                "show_branch",
                "show_model",
                "show_effort",
                "show_activity",
                "show_tps",
                "show_plan",
                "show_context",
            ] {
                map.remove(key);
            }
            w.set(defaults, next);
        }
    });
    let s = section(w, body, "What others see");
    super::filter(p, w, s, "what others see typing visibility indicators");
    let (on, off) = (p.defaults, p.defaults);
    toggle(
        w,
        s,
        "Show others when I'm writing",
        move |w| w.get(on)["writing"] != false,
        move |w| {
            let shown = w.peek(off).unwrap_or(Value::Null)["writing"] != false;
            set(w, off, "writing", (!shown).into());
        },
    );
    note(
        w,
        s,
        "Others in a thread see that you are writing, never what.",
    );
}
