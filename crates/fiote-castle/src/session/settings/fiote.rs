use super::fiotes::state;
use super::parts::{
    Choice, Choices, Chosen, EDGE, FIELD_PAD, FIELD_PAD_Y, Row, SECONDARY, action, array, ask,
    back, beside, buttons, closed, closed_named, combo, confirm, field, field_layout, guard, head,
    line, list, note, only_when, open_picker, picker, primary, readable, row, scroll, section,
    switch, text, trailing, watch, words, words_and_buttons,
};
use super::providers::model_account;
use super::{Leave, Panel, account_label, connect_for, open_thread, refresh};
use lince_content::{
    image::ImageFit,
    reactive::{Memo, RtExt, Signal},
    rows::{NIL, NodeIdx, NodeKind, Role, Semantics},
    style::{Align, LayoutStyle, Sizing, Visual},
    vocab::{FileMode, FileScope},
    world::{ShellEvent, World},
};
use lince_controls::look;
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
    sync::Arc,
};

#[derive(Clone, Default)]
pub(super) struct Draft {
    base: Value,
    base_behavior: Value,
    base_context: Value,
    context: Value,
    base_budget: String,
    settings: Value,
    behavior: Value,
    account: Option<String>,
    budget: String,
    notes: Vec<String>,
    folder: Option<String>,
}

fn token_limit(settings: &Value) -> String {
    settings["context_budget_bytes"]
        .as_u64()
        .map(|b| (b / 3).max(2731).to_string())
        .unwrap_or_default()
}

impl Draft {
    fn new(settings: &Value, behavior: &Value, context: &Value) -> Self {
        Self {
            base: settings.clone(),
            base_behavior: behavior.clone(),
            base_context: context.clone(),
            context: context.clone(),
            base_budget: token_limit(settings),
            settings: settings.clone(),
            behavior: behavior.clone(),
            account: None,
            budget: token_limit(settings),
            notes: Vec::new(),
            folder: None,
        }
    }

    fn lince_access(&self) -> Option<(bool, bool)> {
        self.context.is_object().then(|| {
            (
                self.context["lince_tools"] == true,
                self.context["workspace"] == true,
            )
        })
    }

    fn toggle_lince(&mut self) {
        if let Some((tools, canvas)) = self.lince_access() {
            let enabled = !tools && !canvas;
            self.context["lince_tools"] = enabled.into();
            self.context["workspace"] = enabled.into();
        }
    }

    pub(super) fn changes(&self) -> Vec<&'static str> {
        let differs = |key: &str| self.settings[key] != self.base[key];
        let mut out = Vec::new();
        if differs("enabled") {
            out.push("On");
        }
        if differs("model")
            || self
                .account
                .as_ref()
                .is_some_and(|id| *id != model_account(&self.base))
        {
            out.push("Model");
        }
        if differs("reasoning") {
            out.push("Thinking");
        }
        if differs("fast") {
            out.push("Speed");
        }
        if self.folder.is_some() {
            out.push("Folder");
        }
        if self.budget.trim() != self.base_budget {
            out.push("Context limit");
        }
        if self.context != self.base_context {
            out.push("Context");
        }
        if self.behavior["prompt_parent"] != self.base_behavior["prompt_parent"] {
            out.push("Inherits from");
        }
        if self.behavior["run_assigned"] != self.base_behavior["run_assigned"] {
            out.push("Assigned work");
        }
        out
    }

    fn saved(&mut self, sent: &Self, budget: Option<u64>, context: &Value) {
        self.base = sent.settings.clone();
        self.base["account"] = self.settings["account"].clone();
        self.base["context_budget_bytes"] = json!(budget);
        self.settings["context_budget_bytes"] = json!(budget);
        self.base_budget = token_limit(&self.base);
        self.base_behavior.clone_from(&sent.behavior);
        self.base_context.clone_from(context);
        if self.context == sent.context {
            self.context.clone_from(context);
        }
        if self.budget == sent.budget {
            self.budget.clone_from(&self.base_budget);
        }
        if self.folder == sent.folder {
            self.folder = None;
        }
        if self.account == sent.account {
            self.account = None;
        }
    }
}

fn budget(typed: &str) -> Result<Option<u64>, String> {
    let typed = typed.trim();
    if typed.is_empty() {
        return Ok(None);
    }
    match typed.parse::<u64>() {
        Ok(k) if (2731..=174762).contains(&k) => Ok(Some(k * 3)),
        _ => Err("Choose a context limit between 2,731 and 174,762 tokens.".into()),
    }
}

fn same(read: &Value, sent: &Value) -> bool {
    let path = |v: &Value| text(v, "directory").trim_end_matches('/').to_owned();
    ["enabled", "model", "context_budget_bytes"]
        .into_iter()
        .all(|k| read[k] == sent[k])
        && model_account(read) == model_account(sent)
        && path(read) == path(sent)
}

fn stage(p: &Panel, w: &mut World, record: &str, f: impl FnOnce(&mut Draft)) {
    {
        let mut drafts = p.settings.drafts.borrow_mut();
        let Some(d) = drafts.get_mut(record) else {
            return;
        };
        f(d);
    }
    bump(p, w);
}

fn bump(p: &Panel, w: &mut World) {
    let n = w.peek(p.settings.edited).unwrap_or_default();
    w.set(p.settings.edited, n.wrapping_add(1));
}

fn read<R>(p: &Panel, w: &mut World, record: &str, f: impl FnOnce(&Draft) -> R) -> Option<R> {
    w.get(p.settings.edited);
    p.settings.drafts.borrow().get(record).map(f)
}

pub(super) fn show(p: &Rc<Panel>, w: &mut World, host: NodeIdx, record: &str) {
    let st = &p.settings;
    w.set(st.saved, "".into());
    w.set(st.leave, None);
    w.set(st.beside, Arc::new(BTreeMap::new()));
    refresh(p, w);
    let (fiote, note, open) = (st.fiote, st.note, st.open);
    let watched = record.to_owned();
    watch(p, w, record, true, move |w, reply| match reply {
        Ok(s) => w.set(fiote, Some(s)),
        Err(e)
            if &*e == crate::session::MISSING_FIOTE
                && w.peek(open).flatten().as_deref() == Some(&watched) =>
        {
            w.set(fiote, None);
            w.set(open, None);
            w.set(note, e);
        }
        Err(e) => w.set(note, e),
    });
    let rec = record.to_owned();
    let mut library = Value::Null;
    let status: Memo<Value> = w.memo(move |w| {
        let mut state = w
            .get(fiote)
            .filter(|s| text(&s.visible, "record") == rec)
            .map(|s| s.visible.clone())
            .unwrap_or(Value::Null);
        if state["context_settings"].is_object() {
            library.clone_from(&state["context_settings"]);
        } else if state.is_object() && library.is_object() {
            state["context_settings"] = library.clone();
        }
        state
    });
    let stored = w.memo(move |w| {
        let s = w.read(status);
        (
            s["settings"].clone(),
            s["behavior"].clone(),
            s["context_settings"]["settings"].clone(),
        )
    });
    let (panel, rec) = (p.clone(), record.to_owned());
    w.effect(move |w| {
        let (settings, behavior, context) = w.read(stored);
        if !settings.is_object() {
            return;
        }
        w.untrack(|w| {
            let fresh = {
                let mut drafts = panel.settings.drafts.borrow_mut();
                let d = drafts
                    .entry(rec.clone())
                    .or_insert_with(|| Draft::new(&settings, &behavior, &context));
                let clean = d.changes().is_empty();
                if clean {
                    *d = Draft::new(&settings, &behavior, &context);
                }
                clean
            };
            if fresh {
                bump(&panel, w);
            }
            let on = panel.settings.turn_on.borrow().as_deref() == Some(rec.as_str());
            if on {
                panel.settings.turn_on.replace(None);
                stage(&panel, w, &rec, |d| d.settings["enabled"] = true.into());
            }
        });
    });
    let reset = w.signal(0u64);
    let picking = Rc::new(Cell::new(None));
    granted(p, w, record, picking.clone());
    let page = w.node(
        host,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fill(1.))
            .align(Align::Stretch, Align::Start),
        Visual::NONE,
    );
    let body = scroll(w, page);
    let top = head(w, body);
    let panel = p.clone();
    back(w, top, "Fiotes", move |w| leave(&panel, w, Leave::Back));
    let pictured = picture_of(p, w, record, status);
    let model_at = Rc::new(Cell::new(NIL));
    header(p, w, top, record, status, pictured, model_at.clone());
    super::parts::status(w, top, "Fiote settings status", p.settings.note);
    lince_savvy(p, w, body, record);
    who(p, w, body, record, status, pictured, &picking);
    uses(p, w, body, record, model_at.clone());
    if p.settings.choose_model.borrow().as_deref() == Some(record) {
        p.settings.choose_model.replace(None);
        let accounts = p.settings.accounts;
        let ready = w.memo(move |w| w.read(stored).0.is_object() && !w.get(accounts).is_null());
        w.effect(move |w| {
            if !w.read(ready) {
                return;
            }
            let at = model_at.clone();
            let id = w.after(16_000_000, move |w| open_picker(w, at.get()));
            w.on_cleanup(move |w| w.cancel_timer(id));
        });
    }
    touches(p, w, body, record, status, &picking);
    super::actor_record(p, w, body, record, true);
    let (panel, rec) = (p.clone(), record.to_owned());
    let (source, id) = (p.clone(), record.to_owned());
    super::parts::closed_with(
        w,
        body,
        "Context",
        "Context for this Fiote",
        move |w| match read(&source, w, &id, |d| d.context["workspace"].as_bool()).flatten() {
            Some(true) => "Canvas requests on".into(),
            Some(false) => "Canvas requests off".into(),
            None => "".into(),
        },
        move |w, body| context(&panel, w, body, &rec, status, reset),
    );
    doing(p, w, body, record, status);
    let (panel, rec) = (p.clone(), record.to_owned());
    closed_named(
        w,
        body,
        "Advanced",
        "Advanced for this Fiote",
        move |w, body| advanced(&panel, w, body, &rec, status),
    );
    bar(p, w, page, record, reset);
}

fn leave(p: &Rc<Panel>, w: &mut World, to: Leave) {
    if super::unsaved(p, w) {
        w.set(p.settings.leave, Some(to));
        return;
    }
    go(p, w, to);
}

pub(super) fn escape(p: &Rc<Panel>, w: &mut World) {
    leave(p, w, Leave::Back);
}

fn go(p: &Rc<Panel>, w: &mut World, to: Leave) {
    w.set(p.settings.leave, None);
    match to {
        Leave::Back => {
            let open = w.peek(p.settings.open).flatten();
            p.settings.want.replace(open);
            w.set(p.settings.open, None);
            if !p.settings.return_to_roster.replace(false) {
                p.open_page(
                    w,
                    crate::session::Page::Settings(crate::session::Section::General),
                );
            }
        }
        Leave::Open(record) => w.set(p.settings.open, Some(record)),
    }
}

fn entry(p: &Panel, w: &mut World, record: &str) -> Value {
    w.get(p.settings.list)
        .and_then(|s| {
            array(&s.visible["fiotes"])
                .iter()
                .find(|f| text(f, "record") == record)
                .cloned()
        })
        .unwrap_or(Value::Null)
}

const PICTURE_BYTES: u64 = 4 << 20;
const FACE: f32 = 48.;

fn picture_of(
    p: &Rc<Panel>,
    w: &mut World,
    record: &str,
    status: Memo<Value>,
) -> Memo<Option<String>> {
    let (panel, rec) = (p.clone(), record.to_owned());
    w.memo(move |w| {
        let s = w.read(status);
        let f = entry(&panel, w, &rec);
        [&s["picture"], &s["face"]["picture"], &f["picture"]]
            .into_iter()
            .find_map(|v| v.as_str().filter(|v| !v.is_empty()).map(str::to_owned))
    })
}

fn header(
    p: &Rc<Panel>,
    w: &mut World,
    body: NodeIdx,
    record: &str,
    status: Memo<Value>,
    pictured: Memo<Option<String>>,
    model_at: Rc<Cell<NodeIdx>>,
) {
    let head = w.node(
        body,
        NodeKind::Box,
        LayoutStyle::row()
            .w(Sizing::Fill(1.))
            .gap(12.)
            .align(Align::Start, Align::Start),
        Visual::NONE,
    );
    let (panel, rec) = (p.clone(), record.to_owned());
    let name = w.memo(move |w| {
        let f = entry(&panel, w, &rec);
        match text(&f, "title") {
            "" => rec.clone(),
            t => t.to_owned(),
        }
    });
    let face = w.node(head, NodeKind::Box, LayoutStyle::default(), Visual::NONE);
    let profile = p.clone();
    let rec = record.to_owned();
    w.effect(move |w| {
        let shown = w.read(name);
        let source = w.read(pictured);
        w.untrack(|w| {
            let portrait = match source {
                Some(source) => {
                    let stack = w.node(
                        face,
                        NodeKind::Box,
                        LayoutStyle {
                            dir: lince_content::style::Dir::Free,
                            ..LayoutStyle::default().fixed(FACE, FACE)
                        },
                        Visual::NONE,
                    );
                    let n = w.image_source(
                        stack,
                        LayoutStyle::default().fixed(FACE, FACE),
                        Visual {
                            radius: 12.,
                            ..Visual::NONE
                        },
                        &source,
                        PICTURE_BYTES,
                        ImageFit::Contain,
                    );
                    crate::session::iris::attach(w, stack, &rec, FACE, 12.);
                    w.semantics(
                        n,
                        Semantics {
                            role: Role::Image,
                            name: Some(format!("{shown}'s picture").into()),
                            ..Default::default()
                        },
                    );
                    stack
                }
                None => crate::session::faces::face(w, face, &rec, &shown, "", 0, true, FACE),
            };
            crate::session::iris::profile(&profile, w, portrait, &rec, &shown, true);
        });
    });
    let named = w.node(
        head,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.))
            .gap(2.)
            .align(Align::Stretch, Align::Start),
        Visual::NONE,
    );
    let title = w.bound_label(
        named,
        LayoutStyle::default().w(Sizing::Fill(1.)),
        look::text(look::TITLE, look::INK),
        move |w| Arc::from(w.read(name).as_str()),
    );
    w.semantics(
        title,
        Semantics {
            role: Role::Label,
            name: Some("Fiote name".into()),
            ..Default::default()
        },
    );
    status_line(p, w, named, record, status, model_at);
    let on = w.node(
        head,
        NodeKind::Box,
        LayoutStyle::column()
            .gap(0.)
            .align(Align::End, Align::Start),
        Visual::NONE,
    );
    let (panel, rec) = (p.clone(), record.to_owned());
    let (flip, flipped) = (p.clone(), record.to_owned());
    let b = switch(
        w,
        on,
        "On",
        move |w| read(&panel, w, &rec, |d| d.settings["enabled"] == true).unwrap_or(false),
        move |w| {
            stage(&flip, w, &flipped, |d| {
                let on = d.settings["enabled"] != true;
                d.settings["enabled"] = on.into();
            })
        },
    );
    look::tip(
        w,
        b,
        "Off only stops it answering. Everything here stays editable.",
        false,
    );
    let applies = w.label(
        on,
        LayoutStyle {
            padding: [0., 0., 4., 0.],
            ..LayoutStyle::default()
        },
        look::text(look::SMALL, SECONDARY),
        "Applies from the next reply",
    );
    readable(w, applies, "Applies from the next reply");
    beside(p, w, on, &["On"]);
}

fn status_line(
    p: &Rc<Panel>,
    w: &mut World,
    body: NodeIdx,
    record: &str,
    status: Memo<Value>,
    model_at: Rc<Cell<NodeIdx>>,
) {
    let line = words_and_buttons(w, body);
    let (panel, rec) = (p.clone(), record.to_owned());
    let words_of = w.memo(move |w| {
        let f = entry(&panel, w, &rec);
        let s = w.read(status);
        let accounts = super::fiotes::connected_any(&panel, w);
        let mut saved = state(&f, accounts);
        if saved.is_empty() && s["settings"].is_object() {
            saved = if !array(&s["running"]).is_empty() {
                "Working"
            } else if s["settings"]["enabled"] != true {
                "Off"
            } else {
                ""
            };
        }
        let staged = read(&panel, w, &rec, |d| {
            let changed = d.changes();
            (
                !text(&d.settings, "model").is_empty(),
                d.settings["enabled"] == true,
                changed.contains(&"On") || changed.contains(&"Model"),
            )
        });
        let Some((model, on, changed)) = staged else {
            return "";
        };
        if matches!(saved, "Working" | "Ready") && !changed {
            saved
        } else if !model {
            super::fiotes::missing(on, accounts)
        } else if !on {
            "Off"
        } else if changed {
            ""
        } else {
            saved
        }
    });
    let (panel, rec) = (p.clone(), record.to_owned());
    w.effect(move |w| {
        let state = w.read(words_of);
        w.untrack(|w| {
            if !state.is_empty() {
                let n = w.label(
                    line,
                    LayoutStyle::default(),
                    look::text(look::BODY, SECONDARY),
                    state,
                );
                readable(w, n, state);
            }
            match state {
                "Off" => {
                    let (p, r) = (panel.clone(), rec.clone());
                    let steps = trailing(w, line);
                    action(w, steps, "Turn on", move |w| {
                        stage(&p, w, &r, |d| d.settings["enabled"] = true.into())
                    });
                }
                "Needs a provider" | "Off · Needs a provider" => {
                    let (p, r) = (panel.clone(), rec.clone());
                    let steps = trailing(w, line);
                    action(w, steps, "Connect a provider", move |w| {
                        connect_for(&p, w, &r)
                    });
                }
                "Choose a model" | "Off · Choose a model" => {
                    let at = model_at.clone();
                    let steps = trailing(w, line);
                    action(w, steps, "Choose", move |w| open_picker(w, at.get()));
                }
                _ => (),
            }
        });
    });
}

fn lince_savvy(p: &Rc<Panel>, w: &mut World, body: NodeIdx, record: &str) {
    let (panel, rec) = (p.clone(), record.to_owned());
    let mode = w.memo(move |w| read(&panel, w, &rec, Draft::lince_access).flatten());
    let group = look::column(w, body, 4.);
    only_when(w, group, move |w| w.read(mode).is_some());
    let (panel, rec) = (p.clone(), record.to_owned());
    super::parts::toggle(
        w,
        group,
        "Lince savvy",
        move |w| w.read(mode).is_some_and(|(tools, canvas)| tools || canvas),
        move |w| stage(&panel, w, &rec, Draft::toggle_lince),
    );
    let detail = look::column(w, group, 0.);
    w.effect(move |w| {
        let message = match w.read(mode) {
            Some((false, false)) => "Add Record queries, Actions and canvas requests to this Fiote’s threads. You approve canvas access in the conversation.",
            Some((true, true)) => "This Fiote can use Record queries and Actions, and request canvas access. Customize these tools in Context.",
            Some((false, true)) => "Canvas requests only. Customize this Fiote’s tools in Context.",
            Some((true, false)) => "Record queries and Actions only. Enable canvas requests in Context.",
            None => return,
        };
        w.untrack(|w| note(w, detail, message));
    });
}

fn who(
    p: &Rc<Panel>,
    w: &mut World,
    body: NodeIdx,
    record: &str,
    status: Memo<Value>,
    pictured: Memo<Option<String>>,
    picking: &Rc<Cell<Option<Picking>>>,
) {
    let s = section(w, body, "Who it is");
    let value = line(w, s, "Picture");
    let row = buttons(w, value);
    let (panel, pick) = (p.clone(), picking.clone());
    let b = action(w, row, "Change picture", move |w| {
        choose(&panel, w, &pick, Picking::Picture)
    });
    guard(w, b);
    let (panel, rec) = (p.clone(), record.to_owned());
    w.effect(move |w| {
        if w.read(pictured).is_none() {
            return;
        }
        w.untrack(|w| {
            let (p, r) = (panel.clone(), rec.clone());
            let b = action(w, row, "Remove picture", move |w| picture(&p, w, &r, None));
            guard(w, b);
        });
    });
    let editor = Rc::new(Cell::new(NIL));
    identity(p, w, s, record, editor.clone());
    let value = line(w, s, "Inherits from");
    let (panel, rec) = (p.clone(), record.to_owned());
    let choices: Choices = {
        let (panel, rec) = (p.clone(), record.to_owned());
        Rc::new(move |w: &mut World| {
            let chosen = w
                .untrack(|w| read(&panel, w, &rec, |d| d.behavior["prompt_parent"].clone()))
                .unwrap_or(Value::Null);
            let list = w.untrack(|w| w.get(panel.settings.list));
            let mut out = vec![Choice {
                key: String::new(),
                name: "Nobody".into(),
                detail: "Only its own instructions".into(),
                current: chosen.is_null(),
            }];
            for f in list
                .as_ref()
                .map(|s| array(&s.visible["fiotes"]).to_vec())
                .unwrap_or_default()
            {
                let id = text(&f, "record");
                if id == rec {
                    continue;
                }
                out.push(Choice {
                    key: id.into(),
                    name: text(&f, "title").into(),
                    detail: String::new(),
                    current: chosen == id,
                });
            }
            out
        })
    };
    let chosen: Chosen = {
        let (panel, rec) = (p.clone(), record.to_owned());
        Rc::new(move |w: &mut World, c: &Choice| {
            let parent = if c.key.is_empty() {
                Value::Null
            } else {
                c.key.clone().into()
            };
            stage(&panel, w, &rec, |d| d.behavior["prompt_parent"] = parent);
        })
    };
    picker(
        w,
        value,
        "Inherits from",
        move |w| {
            let parent = read(&panel, w, &rec, |d| d.behavior["prompt_parent"].clone())
                .unwrap_or(Value::Null);
            let Some(id) = parent.as_str() else {
                return "Nobody".into();
            };
            let f = entry(&panel, w, id);
            Arc::from(match text(&f, "title") {
                "" => id,
                t => t,
            })
        },
        choices,
        chosen,
    );
    let (panel, current) = (p.clone(), record.to_owned());
    closed(w, s, "All instructions", move |w, body| {
        let all = look::column(w, body, 4.);
        let (panel, current, editor) = (panel.clone(), current.clone(), editor.clone());
        let sources = w.memo(move |w| {
            let s = w.read(status);
            (s["instructions"].clone(), s["instruction_error"].clone())
        });
        w.effect(move |w| {
            let (sources, error) = w.read(sources);
            w.untrack(|w| {
                note(w, all, error.as_str().unwrap_or(""));
                if array(&sources).is_empty() {
                    note(w, all, "No instructions yet.");
                }
                crate::session::usage::prompt_sources(
                    &panel,
                    w,
                    all,
                    array(&sources),
                    Some((&current, &editor)),
                );
            });
        });
        w.reveal_after_layout(all);
    });
}

fn identity(
    p: &Rc<Panel>,
    w: &mut World,
    body: NodeIdx,
    record: &str,
    instruction_editor: Rc<Cell<NodeIdx>>,
) {
    let (Some(head), Some(text_field)) = (w.schema.id("head"), w.schema.id("body")) else {
        return;
    };
    let sub = p.profile_sub.get().unwrap_or_else(|| {
        let s = w.own_sub();
        p.profile_sub.set(Some(s));
        s
    });
    let query = json!({ "source": "record", "where": [{ "all": [{ "uid_eq": record }] }], "order": [], "limit": 1 }).to_string();
    w.open_query(
        p.item,
        sub,
        Arc::from(query),
        lince_content::bus::SubDemand {
            live: true,
            window: 0..1,
            fields: Arc::from([head, text_field]),
            keys_only: false,
        },
    );
    let host = look::column(w, body, 8.);
    w.effect(move |w| {
        let keys = w.sub_keys(sub);
        let Some(row) = keys.first().and_then(|k| w.sub_record(sub, *k)) else {
            return;
        };
        w.untrack(|w| {
            for (field, label, multiline) in
                [(head, "Name", false), (text_field, "Instructions", true)]
            {
                let value = if multiline {
                    let column = look::column(w, host, 6.);
                    look::label(w, column, look::BODY, SECONDARY, label);
                    column
                } else {
                    line(w, host, label)
                };
                let edge = Visual {
                    border: look::EDGE,
                    border_colour: EDGE,
                    fill: crate::session::CONTROL,
                    radius: look::RADIUS,
                    ..Visual::NONE
                };
                let (parent, layout, visual) = if multiline {
                    let frame = w.node(value, NodeKind::Box, frame_layout(160.), edge);
                    let layout = LayoutStyle {
                        padding: [
                            FIELD_PAD - RING,
                            FIELD_PAD_Y - RING,
                            FIELD_PAD - RING,
                            FIELD_PAD_Y - RING,
                        ],
                        ..LayoutStyle::default().w(Sizing::Fill(1.))
                    };
                    (frame, layout, Visual::NONE)
                } else {
                    (value, field_layout(w, value), edge)
                };
                let editor = if multiline {
                    w.node(
                        parent,
                        NodeKind::Scroll,
                        LayoutStyle::column()
                            .w(Sizing::Fill(1.))
                            .h(Sizing::Fill(1.))
                            .scroll_y(),
                        Visual::NONE,
                    )
                } else {
                    parent
                };
                let f = w.field(
                    editor,
                    layout,
                    visual,
                    look::input_text(),
                    lince_content::world::FieldBinding::Cell { record: row, field },
                    multiline,
                );
                w.semantics(
                    f,
                    Semantics {
                        role: Role::TextInput,
                        name: Some(label.into()),
                        ..Default::default()
                    },
                );
                if !multiline {
                    crate::session::follow_height(w, f, layout);
                    continue;
                }
                instruction_editor.set(f);
                let more = w.signal(false);
                let cue = w.node(value, NodeKind::Box, LayoutStyle::default(), Visual::NONE);
                w.effect(move |w| {
                    if w.get(more) {
                        note(w, cue, "Scroll inside Instructions to read more");
                    }
                });
                only_when(w, cue, move |w| w.get(more));
                note(w, value, "Saves as you type");
                fit_instructions(w, parent, f, layout, more);
            }
        });
    });
}

const RING: f32 = 4.;

fn frame_layout(height: f32) -> LayoutStyle {
    LayoutStyle::column()
        .w(Sizing::Fill(1.))
        .h(Sizing::Fixed(height))
        .pad(RING)
        .clip()
}

fn fit_instructions(
    w: &mut World,
    frame: NodeIdx,
    field: NodeIdx,
    layout: LayoutStyle,
    more: Signal<bool>,
) {
    let item = w.rows.item[frame as usize];
    let edited = w.fields[&field].changed;
    w.effect(move |w| {
        w.track_theme();
        let height = (w.item_size(item)[1] - 168.).clamp(180., 1040.).round();
        let theme = w.theme_of(item);
        let inside = height - 2. * (RING * theme.padding() + theme.length(look::EDGE));
        w.set_layout(frame, frame_layout(height));
        w.set_layout(field, layout.min_h(inside));
    });
    w.effect(move |w| {
        w.track_signal(edited);
        w.track_theme();
        w.item_size(item);
        let id = w.after(50_000_000, move |w| {
            if w.rows.is_live(field) {
                let viewport = w.rows.parent[field as usize];
                w.set(
                    more,
                    w.rows.lbox[field as usize].h > w.rows.lbox[viewport as usize].h + 1.,
                );
            }
        });
        w.on_cleanup(move |w| w.cancel_timer(id));
    });
}

fn model_of(p: &Panel, w: &mut World, record: &str) -> (Value, Value) {
    let accounts = w.get(p.settings.accounts);
    let Some((settings, account)) = read(p, w, record, |d| (d.settings.clone(), d.account.clone()))
    else {
        return (Value::Null, Value::Null);
    };
    let model = text(&settings, "model");
    let owner = array(&accounts["accounts"])
        .iter()
        .find(|a| match &account {
            Some(id) => text(a, "id") == id,
            None => array(&a["used_by"]).iter().any(|r| r == record),
        });
    let Some(owner) = owner else {
        return (Value::Null, Value::Null);
    };
    let m = array(&owner["models"])
        .iter()
        .find(|m| text(m, "id") == model)
        .cloned()
        .unwrap_or_else(|| {
            if array(&owner["models"]).is_empty()
                && !model.is_empty()
                && text(owner, "default_model") == model
            {
                json!({"id":model})
            } else {
                Value::Null
            }
        });
    (owner.clone(), m)
}

fn uses(p: &Rc<Panel>, w: &mut World, body: NodeIdx, record: &str, model_at: Rc<Cell<NodeIdx>>) {
    let s = section(w, body, "What it uses");
    let (panel, rec) = (p.clone(), record.to_owned());
    let ready = w.memo(move |w| read(&panel, w, &rec, |_| ()).is_some());
    only_when(w, s, move |w| w.read(ready));
    let (panel, rec) = (p.clone(), record.to_owned());
    w.effect(move |w| {
        if w.read(ready) {
            w.untrack(|w| model_controls(&panel, w, s, &rec, &model_at));
        } else {
            model_at.set(NIL);
        }
    });
}

fn model_controls(
    p: &Rc<Panel>,
    w: &mut World,
    s: NodeIdx,
    record: &str,
    model_at: &Cell<NodeIdx>,
) {
    let value = line(w, s, "Model");
    let choices: Choices = {
        let (panel, rec) = (p.clone(), record.to_owned());
        Rc::new(move |w: &mut World| {
            let (owner, model) = w.untrack(|w| model_of(&panel, w, &rec));
            let all = w.untrack(|w| w.get(panel.settings.accounts));
            let offers = crate::session::model_offers(&all["accounts"]);
            crate::session::model_choices(&offers, text(&owner, "id"), text(&model, "id"))
        })
    };
    let chosen: Chosen = {
        let (panel, rec) = (p.clone(), record.to_owned());
        Rc::new(move |w: &mut World, c: &Choice| {
            let Some((account, model)) = c.key.split_once('\n') else {
                return;
            };
            let all = w.untrack(|w| w.get(panel.settings.accounts));
            let Some(a) = array(&all["accounts"])
                .iter()
                .find(|a| text(a, "id") == account)
                .cloned()
            else {
                return;
            };
            let m = array(&a["models"])
                .iter()
                .find(|m| text(m, "id") == model)
                .cloned()
                .unwrap_or(Value::Null);
            stage(&panel, w, &rec, |d| {
                d.account = Some(account.to_owned());
                for key in ["provider", "auth_method", "endpoint"] {
                    d.settings[key] = a[key].clone();
                }
                d.settings["model"] = model.into();
                d.notes.clear();
                let levels = array(&m["reasoning"]);
                if !d.settings["reasoning"].is_null()
                    && !levels.iter().any(|l| l == &d.settings["reasoning"])
                {
                    d.settings["reasoning"] = Value::Null;
                    d.notes.push("Thinking is now Automatic.".into());
                }
                if d.settings["fast"] == true && m["fast"] != true {
                    d.settings["fast"] = false.into();
                    d.notes.push("Speed is now Normal.".into());
                }
            });
        })
    };
    let (panel, rec) = (p.clone(), record.to_owned());
    let model = super::parts::model_picker(
        p,
        w,
        value,
        "Model",
        move |w| {
            let (owner, model) = model_of(&panel, w, &rec);
            let typed = read(&panel, w, &rec, |d| text(&d.settings, "model").to_owned())
                .unwrap_or_default();
            if typed.is_empty() {
                return if super::fiotes::connected_any(&panel, w) {
                    "Choose a model".into()
                } else {
                    "Connect a provider first".into()
                };
            }
            let name = match text(&model, "name") {
                "" => typed,
                n => n.to_owned(),
            };
            if owner.is_null() {
                name.into()
            } else {
                crate::session::model_caption(&name, &account_label(&owner))
            }
        },
        choices,
        chosen,
    );
    model_at.set(model);
    let more = look::column(w, s, 8.);
    let (panel, rec) = (p.clone(), record.to_owned());
    let offered = w.memo(move |w| {
        let (_, m) = model_of(&panel, w, &rec);
        (
            array(&m["reasoning"])
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect::<Vec<_>>(),
            m["fast"] == true,
        )
    });
    only_when(w, more, move |w| {
        let (levels, fast) = w.read(offered);
        !levels.is_empty() || fast
    });
    let (panel, rec) = (p.clone(), record.to_owned());
    w.effect(move |w| {
        let (levels, fast) = w.read(offered);
        w.untrack(|w| {
            if !levels.is_empty() {
                let value = line(w, more, "Thinking");
                let mut names: Vec<Arc<str>> = vec!["Automatic".into()];
                names.extend(levels.iter().map(|l| Arc::from(capital(l).as_str())));
                let (p, r, all) = (panel.clone(), rec.clone(), levels.clone());
                let (q, s, known) = (panel.clone(), rec.clone(), levels.clone());
                combo(
                    w,
                    value,
                    "Thinking",
                    "Automatic",
                    move |_| names.clone(),
                    move |w| {
                        let now = read(&p, w, &r, |d| d.settings["reasoning"].clone())
                            .unwrap_or(Value::Null);
                        Some(
                            now.as_str()
                                .and_then(|l| all.iter().position(|x| x == l))
                                .map_or(0, |i| i + 1),
                        )
                    },
                    move |w, i| {
                        let level = i
                            .checked_sub(1)
                            .and_then(|i| known.get(i))
                            .map_or(Value::Null, |l| l.as_str().into());
                        stage(&q, w, &s, |d| d.settings["reasoning"] = level);
                    },
                );
            }
            if fast {
                let value = line(w, more, "Speed");
                let (p, r) = (panel.clone(), rec.clone());
                let (q, s) = (panel.clone(), rec.clone());
                combo(
                    w,
                    value,
                    "Speed",
                    "Normal",
                    |_| vec!["Normal".into(), "Fast".into()],
                    move |w| {
                        Some(usize::from(
                            read(&p, w, &r, |d| d.settings["fast"] == true).unwrap_or(false),
                        ))
                    },
                    move |w, i| stage(&q, w, &s, |d| d.settings["fast"] = (i == 1).into()),
                );
            }
        });
    });
    note(w, s, "Used by new threads. Current threads keep theirs.");
    beside(p, w, s, &["Model", "Thinking", "Speed"]);
    let notes = look::column(w, s, 4.);
    let (panel, rec) = (p.clone(), record.to_owned());
    let any = w.memo(move |w| read(&panel, w, &rec, |d| !d.notes.is_empty()).unwrap_or(false));
    only_when(w, notes, move |w| w.read(any));
    let (panel, rec) = (p.clone(), record.to_owned());
    w.effect(move |w| {
        let said = read(&panel, w, &rec, |d| d.notes.clone()).unwrap_or_default();
        w.untrack(|w| {
            for n in said {
                words(w, notes, &n);
            }
        });
    });
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

fn touches(
    p: &Rc<Panel>,
    w: &mut World,
    body: NodeIdx,
    record: &str,
    status: Memo<Value>,
    picking: &Rc<Cell<Option<Picking>>>,
) {
    let s = section(w, body, "What it may touch");
    let value = line(w, s, "Folder");
    let shown = look::column(w, value, 4.);
    let (panel, rec) = (p.clone(), record.to_owned());
    let folder = w.memo(move |w| {
        let state = w.read(status);
        (
            state["working_directory"].clone(),
            super::folder_label(&state),
        )
    });
    let pick = picking.clone();
    w.effect(move |w| {
        let (wd, label) = w.read(folder);
        let staged = read(&panel, w, &rec, |d| d.folder.clone()).flatten();
        w.untrack(|w| {
            let effective = text(&wd, "effective");
            let said = match (&staged, effective.is_empty()) {
                (Some(chosen), _) if chosen.is_empty() => {
                    "The parent's folder, once saved".to_owned()
                }
                (Some(chosen), _) => format!("{}, once saved", chosen_name(chosen)),
                (None, true) => "No folder".to_owned(),
                (None, false) => label,
            };
            let row = if staged.is_none() && effective.is_empty() {
                let row = words_and_buttons(w, shown);
                words(w, row, &said);
                trailing(w, row)
            } else {
                let line = super::parts::on_caption_line(w, shown);
                super::parts::folder_path(w, line, &said, look::text(look::BODY, look::INK));
                buttons(w, shown)
            };
            let (p, k) = (panel.clone(), pick.clone());
            let b = action(w, row, "Change", move |w| {
                choose(&p, w, &k, Picking::Folder)
            });
            guard(w, b);
            let own = !text(&wd, "configured").is_empty();
            if own || staged.as_deref().is_some_and(|s| !s.is_empty()) {
                let (p, r) = (panel.clone(), rec.clone());
                let b = action(w, row, "Use parent's", move |w| {
                    stage(&p, w, &r, |d| d.folder = own.then(String::new))
                });
                guard(w, b);
            }
            note(w, shown, text(&wd, "error"));
            if staged.is_none() && !effective.is_empty() {
                super::folder_permissions(
                    &panel,
                    w,
                    shown,
                    &rec,
                    None,
                    effective,
                    text(&wd, "scope"),
                    true,
                );
            }
        });
    });
    note(
        w,
        value,
        "Applies to threads without a project folder. Inherited folders never inherit permission exceptions.",
    );
    beside(p, w, value, &["Folder"]);
}

fn chosen_name(chosen: &str) -> &str {
    chosen
        .rsplit_once(" [file:")
        .map_or(chosen, |(name, _)| name)
}

#[derive(Clone, Copy)]
enum Picking {
    Folder,
    Picture,
}

fn choose(p: &Rc<Panel>, w: &mut World, picking: &Cell<Option<Picking>>, what: Picking) {
    if p.directory_pick.borrow().is_some() || p.entry.pick.get().is_some() {
        w.set(
            p.settings.note,
            "Finish choosing the other file first.".into(),
        );
        return;
    }
    picking.set(Some(what));
    let scope = match what {
        Picking::Folder => FileScope::Folder,
        Picking::Picture => FileScope::File,
    };
    w.pick_file(p.item, FileMode::Read, scope, false);
}

fn granted(p: &Rc<Panel>, w: &mut World, record: &str, picking: Rc<Cell<Option<Picking>>>) {
    let (panel, rec) = (p.clone(), record.to_owned());
    w.on_shell(Rc::new(move |w, event| match event {
        ShellEvent::FileGranted { item, grants } if *item == panel.item => {
            let Some(what) = picking.take() else {
                return;
            };
            let Some(g) = grants.first() else {
                return;
            };
            let name = g.name.replace(['\r', '\n', '[', ']'], " ");
            let chosen = format!("{name} [{}]", g.source);
            match what {
                Picking::Folder => stage(&panel, w, &rec, |d| d.folder = Some(chosen)),
                Picking::Picture if !image(&name) => w.set(
                    panel.settings.note,
                    "Choose a picture: a PNG, JPEG, WebP or GIF file.".into(),
                ),
                Picking::Picture => picture(&panel, w, &rec, Some(chosen)),
            }
        }
        ShellEvent::FileRefused { item, reason }
            if *item == panel.item && picking.take().is_some() =>
        {
            w.set(panel.settings.note, reason.to_string().into());
        }
        _ => (),
    }));
}

fn image(name: &str) -> bool {
    let extension = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    matches!(
        extension.as_deref(),
        Some("png" | "jpg" | "jpeg" | "webp" | "gif")
    )
}

pub(super) fn picture(p: &Rc<Panel>, w: &mut World, record: &str, chosen: Option<String>) {
    let note = p.settings.note;
    let removed = chosen.is_none();
    let id = record.to_owned();
    let item = p.item;
    w.set(note, "Saving the picture…".into());
    ask(
        p,
        w,
        "Picture",
        json!({"record":record,"picture":chosen}),
        move |w, reply| match reply {
            Ok(s) => {
                if let Some(h) = w.ext::<crate::session::iris::Hub>() {
                    h.refresh(w, item, &id);
                }
                let said: Arc<str> = match text(&s.visible, "saved") {
                    "" if removed => "Picture removed.".into(),
                    "" => "Picture saved.".into(),
                    saved => saved.into(),
                };
                w.set(note, said);
            }
            Err(e) => w.set(note, e),
        },
    );
}

fn doing(p: &Rc<Panel>, w: &mut World, body: NodeIdx, record: &str, status: Memo<Value>) {
    let s = section(w, body, "What it is doing");
    let work = w.memo(move |w| {
        let s = w.read(status);
        json!({
            "activations": s["activations"],
            "tasks": s["tasks"],
            "handoffs": s["handoffs"],
            "running": s["running"],
        })
    });
    let summary = look::row(w, s, 8.);
    let row_of = buttons(w, s);
    let (panel, rec) = (p.clone(), record.to_owned());
    action(w, row_of, "Run now", move |w| {
        let note = panel.settings.note;
        ask(
            &panel,
            w,
            "Activate",
            json!({"record":rec,"value":"1","request_id":""}),
            move |w, reply| match reply {
                Ok(_) => w.set(note, "Started.".into()),
                Err(e) => w.set(note, e),
            },
        );
    });
    let (panel, rec) = (p.clone(), record.to_owned());
    confirm(w, row_of, "Stop all its work", move |w| {
        let note = panel.settings.note;
        ask(
            &panel,
            w,
            "CancelActivations",
            json!({"record":rec}),
            move |w, reply| match reply {
                Ok(_) => w.set(note, "Stopped its work.".into()),
                Err(e) => w.set(note, e),
            },
        );
    });
    let value = line(w, s, "Assigned work");
    let (panel, rec) = (p.clone(), record.to_owned());
    let (flip, flipped) = (p.clone(), record.to_owned());
    switch(
        w,
        value,
        "Assigned work starts by itself",
        move |w| read(&panel, w, &rec, |d| d.behavior["run_assigned"] == true).unwrap_or(false),
        move |w| {
            stage(&flip, w, &flipped, |d| {
                let on = d.behavior["run_assigned"] != true;
                d.behavior["run_assigned"] = on.into();
            })
        },
    );
    let rows = list(w, s);
    let busy = w.memo(move |w| {
        let work = w.read(work);
        ["activations", "tasks", "handoffs"]
            .iter()
            .any(|k| !array(&work[*k]).is_empty())
    });
    only_when(w, rows, move |w| w.read(busy));
    let (panel, rec) = (p.clone(), record.to_owned());
    w.effect(move |w| {
        let work = w.read(work);
        w.untrack(|w| items(&panel, w, summary, rows, &rec, &work));
    });
}

fn said(state: &str) -> &'static str {
    match state {
        "queued" | "waiting" | "pending" => "Waiting",
        "running" | "working" | "started" => "Working",
        "failed" | "error" => "Failed",
        "cancelled" | "canceled" | "stopped" => "Stopped",
        "" => "",
        _ => "Done",
    }
}

fn items(
    p: &Rc<Panel>,
    w: &mut World,
    summary: NodeIdx,
    list: NodeIdx,
    record: &str,
    work: &Value,
) {
    struct Item {
        title: String,
        detail: String,
        state: &'static str,
        thread: String,
        stop: Option<(&'static str, Value)>,
        retry: Option<Value>,
    }
    let mut all = Vec::new();
    for a in array(&work["activations"]) {
        let cause = &a["cause"];
        let title = ["title", "label", "name", "kind"]
            .into_iter()
            .map(|k| text(cause, k))
            .find(|s| !s.is_empty())
            .unwrap_or("Run")
            .to_owned();
        let state = said(text(a, "state"));
        let thread = text(a, "thread").to_owned();
        all.push(Item {
            title,
            detail: text(a, "detail").into(),
            state,
            stop: (state == "Working" && !thread.is_empty())
                .then(|| ("Stop", json!({"thread":thread}))),
            thread,
            retry: None,
        });
    }
    for t in array(&work["tasks"]) {
        let state = said(text(t, "state"));
        let thread = text(t, "thread").to_owned();
        all.push(Item {
            title: text(t, "title").into(),
            detail: text(t, "detail").into(),
            state,
            stop: (state == "Working").then(|| ("Stop", json!({"thread":thread}))),
            retry: (state == "Failed").then(|| json!({"record":record,"thread":thread})),
            thread,
        });
    }
    for h in array(&work["handoffs"]) {
        let state = said(text(h, "state"));
        let thread = text(h, "thread").to_owned();
        all.push(Item {
            title: format!("Asked {}", text(h, "target")),
            detail: text(h, "detail").into(),
            state,
            stop: (state == "Working" && !thread.is_empty())
                .then(|| ("StopChild", json!({"record":record,"thread":thread}))),
            thread,
            retry: None,
        });
    }
    let working = all.iter().filter(|i| i.state == "Working").count();
    let waiting = all.iter().filter(|i| i.state == "Waiting").count();
    words(
        w,
        summary,
        &match (working, waiting) {
            (0, 0) => "Nothing in progress".to_owned(),
            (n, 0) => format!("{n} in progress"),
            (0, m) => format!("{m} waiting"),
            (n, m) => format!("{n} in progress, {m} waiting"),
        },
    );
    if all.is_empty() {
        return;
    }
    for item in all.into_iter().take(50) {
        let open = (!item.thread.is_empty()).then(|| {
            let (panel, rec, thread) = (p.clone(), record.to_owned(), item.thread.clone());
            Rc::new(move |w: &mut World| open_thread(&panel, w, &rec, &thread))
                as Rc<dyn Fn(&mut World)>
        });
        let (_, r) = row(
            w,
            list,
            &Row {
                title: item.title,
                detail: item.detail,
                state: item.state.into(),
                ..Default::default()
            },
            open,
        );
        let note = p.settings.note;
        if let Some((name, fields)) = item.stop {
            let panel = p.clone();
            action(w, r, "Stop", move |w| {
                ask(
                    &panel,
                    w,
                    name,
                    fields.clone(),
                    move |w, reply| match reply {
                        Ok(_) => w.set(note, "Stopped.".into()),
                        Err(e) => w.set(note, e),
                    },
                )
            });
        } else if let Some(fields) = item.retry {
            let panel = p.clone();
            action(w, r, "Retry", move |w| {
                ask(
                    &panel,
                    w,
                    "RetryAssignment",
                    fields.clone(),
                    move |w, reply| match reply {
                        Ok(_) => w.set(note, "Started again.".into()),
                        Err(e) => w.set(note, e),
                    },
                )
            });
        } else if !item.thread.is_empty() {
            let (panel, rec, thread) = (p.clone(), record.to_owned(), item.thread.clone());
            action(w, r, "Open thread", move |w| {
                open_thread(&panel, w, &rec, &thread)
            });
        }
    }
}

fn context(
    p: &Rc<Panel>,
    w: &mut World,
    body: NodeIdx,
    record: &str,
    status: Memo<Value>,
    reset: Signal<u64>,
) {
    let item = p.item;
    let narrow = w.memo(move |w| w.item_size(item)[0] < 420.);
    let info = w.memo(move |w| {
        let state = w.read(status);
        (
            state["context_settings"].clone(),
            state["agent"].is_object(),
        )
    });
    let (panel, rec) = (p.clone(), record.to_owned());
    let selection = w.memo(move |w| {
        read(&panel, w, &rec, |draft| {
            draft.context.is_null() && draft.base_context.is_object()
        })
    });
    let (panel, rec) = (p.clone(), record.to_owned());
    let controls = look::column(w, body, 8.);
    w.effect(move |w| {
        let (info, external) = w.read(info);
        let selected = w.read(selection);
        w.read(narrow);
        w.get(reset);
        w.untrack(|w| {
            let Some(shared) = selected else { return };
            context_controls(&panel, w, controls, &rec, &info, external, shared);
        });
    });
}

fn context_controls(
    p: &Rc<Panel>,
    w: &mut World,
    body: NodeIdx,
    record: &str,
    info: &Value,
    external: bool,
    shared: bool,
) {
    let value = line(w, body, "Context limit");
    let initial = w
        .untrack(|w| read(p, w, record, |d| d.budget.clone()))
        .unwrap_or_default();
    let limit = field(w, value, "Context limit", &initial, 6);
    note(
        w,
        value,
        if external {
            "2,731–174,762 tokens. Leave empty to follow the agent. Lince can request compaction at 80% when the agent supports it."
        } else {
            "2,731–174,762 tokens. Leave empty to follow the model. The local limit is approximate. Native requests compact at 80%."
        },
    );
    beside(p, w, value, &["Context limit"]);
    let (panel, rec) = (p.clone(), record.to_owned());
    w.effect(move |w| {
        let typed = w
            .field_value(limit)
            .map(|(t, _)| t.to_string())
            .unwrap_or_default();
        w.untrack(|w| {
            let same = read(&panel, w, &rec, |d| d.budget == typed).unwrap_or(true);
            if !same {
                stage(&panel, w, &rec, |d| d.budget = typed);
            }
        });
    });
    if shared {
        note(
            w,
            body,
            "Save to remove this Fiote’s override and follow the shared defaults. Its private skills will stay on disk.",
        );
        note(w, body, text(info, "default_path"));
        let (panel, rec) = (p.clone(), record.to_owned());
        action(w, body, "Keep local settings", move |w| {
            stage(&panel, w, &rec, |d| d.context = d.base_context.clone())
        });
        return;
    }
    note(w, body, text(info, "error"));
    if !info["settings"].is_object() {
        return;
    }
    let source = if info["inherited"] == true {
        "Using shared defaults. Save changes to create a local override."
    } else {
        "This Fiote has its own settings."
    };
    note(w, body, source);
    note(w, body, text(info, "path"));
    for (key, label) in [
        ("skills", "Use skills"),
        (
            "manage",
            "Let this Fiote manage private skills and startup choices",
        ),
        ("lince_tools", "Offer Lince tools, including through MCP"),
        ("workspace", "Offer the canvas when available"),
        ("project_guidance", "Read project AGENTS.md"),
    ] {
        if external && key == "project_guidance" {
            continue;
        }
        let value = line(w, body, label);
        let (panel, rec) = (p.clone(), record.to_owned());
        let (target, id) = (p.clone(), record.to_owned());
        switch(
            w,
            value,
            label,
            move |w| read(&panel, w, &rec, |d| d.context[key] == true).unwrap_or(false),
            move |w| {
                stage(&target, w, &id, |d| {
                    d.context[key] = json!(d.context[key] != true)
                });
            },
        );
    }
    note(
        w,
        body,
        if external {
            "Restricted agents run offline without host credentials or MCP. In unrestricted mode, the canvas switch lets the agent request a nearby layout or changes. You approve access in the conversation."
        } else {
            "Enable the canvas to let this Fiote request a nearby layout or changes. You approve access in the conversation. Lince tools separately enable Record queries and Actions. Chat only removes all tools and startup skills."
        },
    );
    for (key, label, separator) in [
        ("directories", "Additional skill folders", "|"),
        ("disabled_tools", "Hidden tool names", ","),
    ] {
        let value = line(w, body, label);
        let initial = read(p, w, record, |d| {
            array(&d.context[key])
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(separator)
        })
        .unwrap_or_default();
        let editor = field(w, value, label, &initial, 4096);
        note(
            w,
            value,
            if key == "directories" {
                "Full paths separated by |. Each folder contains one subfolder per skill with a SKILL.md. Save to discover new skills."
            } else {
                "Separate tool names with commas."
            },
        );
        let (panel, id) = (p.clone(), record.to_owned());
        w.effect(move |w| {
            let raw = w
                .field_value(editor)
                .map(|(s, _)| s.to_string())
                .unwrap_or_default();
            let list = json!(
                raw.split(separator)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
            );
            w.untrack(|w| {
                if read(&panel, w, &id, |d| {
                    d.context[key] != list && d.context.is_object()
                })
                .unwrap_or(false)
                {
                    stage(&panel, w, &id, |d| d.context[key] = list);
                }
            });
        });
    }
    let library = section(w, body, "Skills");
    note(
        w,
        library,
        if external {
            "Startup skills are sent on a new agent session and after compaction. Available skills load on demand. Excluded skills are hidden."
        } else {
            "Available skills load on demand. Startup skills are sent with each native request. Excluded skills are hidden."
        },
    );
    for (skill, entry) in info["catalogue"].as_object().into_iter().flatten() {
        let value = line(w, library, skill);
        if entry["missing"] == true {
            note(
                w,
                value,
                "This skill is missing. Restore it or remove it from startup.",
            );
        }
        note(w, value, text(entry, "description"));
        note(w, value, text(entry, "path"));
        let actions = buttons(w, value);
        for (key, label) in [("startup", "At startup"), ("excluded", "Exclude")] {
            let (panel, rec, name) = (p.clone(), record.to_owned(), skill.clone());
            let (target, id, selected) = (p.clone(), record.to_owned(), skill.clone());
            super::parts::switch_as(
                w,
                actions,
                &format!("{label} {name}"),
                Some(label),
                move |w| {
                    read(&panel, w, &rec, |d| {
                        array(&d.context[key]).iter().any(|s| s == &name)
                    })
                    .unwrap_or(false)
                },
                move |w| {
                    stage(&target, w, &id, |d| {
                        let settings = &mut d.context;
                        let on = array(&settings[key]).iter().any(|s| s == &selected);
                        for group in ["startup", "excluded"] {
                            let mut list = array(&settings[group]).to_vec();
                            list.retain(|s| s != &selected);
                            if group == key && !on {
                                list.push(json!(selected));
                            }
                            settings[group] = json!(list);
                        }
                    });
                },
            );
        }
    }
    if info["inherited"] == false {
        let (panel, rec) = (p.clone(), record.to_owned());
        action(w, body, "Use shared defaults", move |w| {
            stage(&panel, w, &rec, |d| d.context = Value::Null)
        });
    }
}

fn advanced(p: &Rc<Panel>, w: &mut World, body: NodeIdx, record: &str, status: Memo<Value>) {
    let value = line(w, body, "Record");
    words(w, value, record);
    let reasons = look::column(w, body, 8.);
    let (panel, rec) = (p.clone(), record.to_owned());
    w.effect(move |w| {
        let s = w.read(status);
        let list = w.get(panel.settings.list);
        w.untrack(|w| {
            let fiotes = list
                .as_ref()
                .map(|l| array(&l.visible["fiotes"]).to_vec())
                .unwrap_or_default();
            let reason = if fiotes.len() <= 1 {
                Some("It is the only Fiote, so it cannot be deleted.")
            } else if fiotes.iter().any(|f| super::fiotes::parent(f) == rec) {
                Some("Other Fiotes inherit from it: delete or move them first.")
            } else if !array(&s["running"]).is_empty() {
                Some("It is working: stop its work first.")
            } else {
                None
            };
            if let Some(reason) = reason {
                note(w, reasons, reason);
                return;
            }
            let (p, r) = (panel.clone(), rec.clone());
            confirm(w, reasons, "Delete this Fiote", move |w| {
                let (note, panel, gone) = (p.settings.note, p.clone(), r.clone());
                ask(
                    &p,
                    w,
                    "Delete",
                    json!({"record":r}),
                    move |w, reply| match reply {
                        Ok(_) => {
                            panel.settings.drafts.borrow_mut().remove(&gone);
                            w.set(panel.settings.open, None);
                            w.set(note, "Deleted.".into());
                        }
                        Err(e) => w.set(note, e),
                    },
                );
            });
        });
    });
}

fn bar(p: &Rc<Panel>, w: &mut World, page: NodeIdx, record: &str, reset: Signal<u64>) {
    let foot = w.node(
        page,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.)).gap(6.),
        Visual::NONE,
    );
    let (panel, rec) = (p.clone(), record.to_owned());
    let (saved, leave_to) = (p.settings.saved, p.settings.leave);
    let item = p.item;
    let narrow = w.memo(move |w| w.item_size(item)[0] < 480.);
    w.effect(move |w| {
        let notice = w.get(saved);
        if &*notice != "Saved" {
            return;
        }
        let timer = w.after(3_000_000_000, move |w| {
            if w.peek(saved).is_some_and(|s| Arc::ptr_eq(&s, &notice)) {
                w.set(saved, "".into());
            }
        });
        w.on_cleanup(move |w| w.cancel_timer(timer));
    });
    w.effect(move |w| {
        let changes = read(&panel, w, &rec, |d| d.changes()).unwrap_or_default();
        let line_now = w.get(saved);
        let leaving = w.get(leave_to);
        let narrow = w.read(narrow);
        w.untrack(|w| {
            let shown = !changes.is_empty() || !line_now.is_empty();
            w.set_visual(
                foot,
                Visual {
                    fill: if shown { super::parts::HAIRLINE } else { 0 },
                    ..Visual::NONE
                },
            );
            let pad = if shown { [16., 8., 16., 8.] } else { [0.; 4] };
            w.set_layout(
                foot,
                LayoutStyle {
                    padding: pad,
                    ..LayoutStyle::column().w(Sizing::Fill(1.)).gap(6.)
                },
            );
            if !shown {
                return;
            }
            let what = changes.join(", ");
            let saving = panel.settings.saving.get();
            if !line_now.is_empty()
                && (saving || changes.is_empty() || line_now.starts_with("Not saved"))
            {
                let n = look::paragraph(
                    w,
                    foot,
                    look::SMALL,
                    if line_now.starts_with("Not saved") {
                        look::DANGER
                    } else {
                        SECONDARY
                    },
                    &line_now,
                );
                w.semantics(
                    n,
                    Semantics {
                        role: Role::Label,
                        name: Some("Save state".into()),
                        value: Some(line_now.clone()),
                        live: Some(lince_content::rows::Live::Polite),
                        ..Default::default()
                    },
                );
            }
            if saving || changes.is_empty() {
                return;
            }
            let label = if leaving.is_some() {
                format!("Save changes to {what} before leaving?")
            } else {
                format!("Unsaved: {what}")
            };
            let row = if narrow {
                look::paragraph(w, foot, look::SMALL, look::INK, &label);
                buttons(w, foot)
            } else {
                let row = look::row(w, foot, 8.);
                let n = w.label(
                    row,
                    LayoutStyle::default().w(Sizing::Fill(1.)),
                    look::text(look::BODY, look::INK),
                    &label,
                );
                readable(w, n, &label);
                row
            };
            if let Some(to) = leaving {
                let (p, r, t) = (panel.clone(), rec.clone(), to.clone());
                primary(w, row, "Save changes", move |w| {
                    save(&p, w, &r, Some(t.clone()), reset)
                });
                let (p, r, t) = (panel.clone(), rec.clone(), to.clone());
                action(w, row, "Discard", move |w| {
                    discard(&p, w, &r, reset);
                    go(&p, w, t.clone());
                });
                let p = panel.clone();
                action(w, row, "Keep editing", move |w| {
                    w.set(p.settings.leave, None)
                });
                return;
            }
            let (p, r) = (panel.clone(), rec.clone());
            action(w, row, "Cancel", move |w| discard(&p, w, &r, reset));
            let (p, r) = (panel.clone(), rec.clone());
            primary(w, row, "Save changes", move |w| {
                save(&p, w, &r, None, reset)
            });
        });
    });
}

fn discard(p: &Rc<Panel>, w: &mut World, record: &str, reset: Signal<u64>) {
    if let Some(d) = p.settings.drafts.borrow_mut().get_mut(record) {
        *d = Draft::new(&d.base, &d.base_behavior, &d.base_context);
    }
    w.set(p.settings.saved, "".into());
    let n = w.peek(reset).unwrap_or_default();
    w.set(reset, n.wrapping_add(1));
    bump(p, w);
}

struct Job {
    panel: Rc<Panel>,
    record: String,
    draft: Draft,
    budget: Option<u64>,
    then: Option<Leave>,
    reset: Signal<u64>,
    configured: RefCell<String>,
    moved: RefCell<String>,
}

fn save(p: &Rc<Panel>, w: &mut World, record: &str, then: Option<Leave>, reset: Signal<u64>) {
    let st = &p.settings;
    if st.saving.get() {
        return;
    }
    let Some(draft) = st.drafts.borrow().get(record).cloned() else {
        return;
    };
    if draft.changes().is_empty() {
        return;
    }
    let budget = match budget(&draft.budget) {
        Ok(_) if draft.budget.trim() == draft.base_budget => {
            draft.base["context_budget_bytes"].as_u64()
        }
        Ok(b) => b,
        Err(e) => {
            w.set(st.saved, format!("Not saved: {e}").into());
            w.set(st.leave, None);
            return;
        }
    };
    st.saving.set(true);
    w.set(st.saved, "Saving…".into());
    let job = Rc::new(Job {
        panel: p.clone(),
        record: record.to_owned(),
        draft,
        budget,
        then,
        reset,
        configured: RefCell::default(),
        moved: RefCell::default(),
    });
    account_step(job, w);
}

fn account_step(job: Rc<Job>, w: &mut World) {
    let d = &job.draft;
    let Some(account) = d.account.clone().filter(|_| d.changes().contains(&"Model")) else {
        return configure_step(job, w, None);
    };
    let fields = json!({"record":job.record,"account":account,"model":d.settings["model"]});
    let panel = job.panel.clone();
    ask(
        &panel,
        w,
        "UseAccount",
        fields,
        move |w, reply| match reply {
            Ok(s) if text(&s.visible, "saved").starts_with("Saved") => {
                let stored = s.visible["settings"].clone();
                if model_account(&stored) != account
                    || stored["model"] != job.draft.settings["model"]
                {
                    return fail(&job, w, "The Fiote kept a different account or model.");
                }
                super::update_accounts(&job.panel, w, &s.visible["accounts"]);
                configure_step(job, w, Some(stored));
            }
            Ok(s) => fail(&job, w, text(&s.visible, "saved")),
            Err(e) => fail(&job, w, &e),
        },
    );
}

fn configure_step(job: Rc<Job>, w: &mut World, after: Option<Value>) {
    let changes = job.draft.changes();
    let wanted = ["On", "Model", "Thinking", "Speed", "Context limit"];
    if !changes.iter().any(|c| wanted.contains(c)) {
        return folder_step(job, w);
    }
    let mut settings = job.draft.settings.clone();
    if let Some(stored) = after.filter(Value::is_object) {
        for key in ["provider", "auth_method", "endpoint", "account", "model"] {
            settings[key] = stored[key].clone();
        }
    }
    settings["context_budget_bytes"] = json!(job.budget);
    let fields = json!({"record":job.record,"settings":settings,"api_key":null});
    let panel = job.panel.clone();
    ask(
        &panel,
        w,
        "Configure",
        fields,
        move |w, reply| match reply {
            Ok(s) => {
                let saved = text(&s.visible, "saved");
                if !saved.is_empty() && !saved.starts_with("Saved") {
                    return fail(&job, w, saved);
                }
                if !same(&s.visible["settings"], &settings) {
                    return fail(&job, w, "The Fiote kept other settings than the ones sent.");
                }
                if let Some(d) = job.panel.settings.drafts.borrow_mut().get_mut(&job.record) {
                    d.settings["account"] = settings["account"].clone();
                }
                job.configured.replace(saved.to_owned());
                folder_step(job, w);
            }
            Err(e) => fail(&job, w, &e),
        },
    );
}

fn folder_step(job: Rc<Job>, w: &mut World) {
    let Some(folder) = job.draft.folder.clone() else {
        return behavior_step(job, w);
    };
    let fields = json!({"record":job.record,"directory":folder});
    let panel = job.panel.clone();
    ask(
        &panel,
        w,
        "WorkingDirectory",
        fields,
        move |w, reply| match reply {
            Ok(s) => {
                let saved = text(&s.visible, "saved");
                if !saved.is_empty() && !saved.starts_with("Saved") {
                    return fail(&job, w, saved);
                }
                let own = text(&s.visible["working_directory"], "configured");
                if folder.is_empty() != own.is_empty() {
                    return fail(&job, w, "The Fiote kept the folder it had.");
                }
                job.moved.replace(saved.to_owned());
                behavior_step(job, w);
            }
            Err(e) => fail(&job, w, &e),
        },
    );
}

fn behavior_step(job: Rc<Job>, w: &mut World) {
    let changes = job.draft.changes();
    if !changes.contains(&"Inherits from") && !changes.contains(&"Assigned work") {
        return context_step(job, w);
    }
    let want = job.draft.behavior.clone();
    let fields = json!({
        "record": job.record,
        "prompt_parent": want["prompt_parent"],
        "run_assigned": want["run_assigned"] == true,
    });
    let panel = job.panel.clone();
    ask(&panel, w, "Behavior", fields, move |w, reply| match reply {
        Ok(s)
            if s.visible["behavior"]["prompt_parent"] == want["prompt_parent"]
                && (s.visible["behavior"]["run_assigned"] == true)
                    == (want["run_assigned"] == true) =>
        {
            context_step(job, w)
        }
        Ok(_) => fail(&job, w, "The Fiote kept what it inherited before."),
        Err(e) => fail(&job, w, &e),
    });
}

fn context_step(job: Rc<Job>, w: &mut World) {
    if !job.draft.changes().contains(&"Context") {
        return done(&job, w, &job.draft.context);
    }
    let settings = job.draft.context.clone();
    let panel = job.panel.clone();
    ask(
        &panel,
        w,
        "ContextSettings",
        json!({"record":job.record,"settings":settings}),
        move |w, reply| match reply {
            Ok(s)
                if s.visible["context_settings"]["settings"].is_object()
                    && ((settings.is_null()
                        && s.visible["context_settings"]["inherited"] == true)
                        || s.visible["context_settings"]["settings"] == settings) =>
            {
                w.set(job.panel.settings.fiote, Some(s.clone()));
                done(&job, w, &s.visible["context_settings"]["settings"]);
            }
            Ok(_) => fail(
                &job,
                w,
                "The saved context settings differ. Review this Fiote.",
            ),
            Err(e) => fail(&job, w, &e),
        },
    );
}

fn done(job: &Job, w: &mut World, context: &Value) {
    let st = &job.panel.settings;
    st.saving.set(false);
    let pending = {
        let mut drafts = st.drafts.borrow_mut();
        drafts.get_mut(&job.record).is_some_and(|d| {
            d.saved(&job.draft, job.budget, context);
            !d.changes().is_empty()
        })
    };
    let mut said = BTreeMap::new();
    for change in job.draft.changes() {
        let words = if change == "Folder" {
            job.moved.borrow().clone()
        } else {
            job.configured.borrow().clone()
        };
        if words.starts_with("Saved") && words.len() > "Saved".len() {
            said.insert(change, Arc::<str>::from(words.as_str()));
        }
    }
    w.set(st.beside, Arc::new(said));
    w.set(st.saved, "Saved".into());
    let n = w.peek(job.reset).unwrap_or_default();
    w.set(job.reset, n.wrapping_add(1));
    bump(&job.panel, w);
    if pending {
        w.set(st.leave, None);
    } else if let Some(to) = job.then.clone() {
        go(&job.panel, w, to);
    }
}

fn fail(job: &Job, w: &mut World, reason: &str) {
    let st = &job.panel.settings;
    st.saving.set(false);
    let line = if reason.starts_with("Not saved") {
        reason.to_owned()
    } else {
        format!("Not saved: {reason}")
    };
    w.set(st.saved, line.into());
    w.set(st.leave, None);
    bump(&job.panel, w);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lince_savvy_changes_only_this_fiotes_tool_choices() {
        let options = json!({
            "workspace":false, "lince_tools":false, "startup":["short"],
            "skills":true, "disabled_tools":["lince_action"], "directories":["/example"]
        });
        let mut chosen = Draft::new(&json!({}), &json!({}), &options);
        let other = chosen.clone();
        chosen.toggle_lince();
        assert_eq!(chosen.lince_access(), Some((true, true)));
        assert_eq!(chosen.changes(), ["Context"]);
        assert_eq!(other.context, options);
        chosen.toggle_lince();
        assert_eq!(chosen.context, options);
        assert!(chosen.changes().is_empty());
        for key in ["workspace", "lince_tools"] {
            chosen.context[key] = true.into();
            chosen.toggle_lince();
            assert_eq!(chosen.context, options);
        }
        chosen.context = Value::Null;
        chosen.toggle_lince();
        assert!(chosen.context.is_null());
    }

    #[test]
    fn the_visible_fiote_portrait_opens_the_generator_for_initials_and_files() {
        use crate::session::iris;
        for (source, portrait) in [
            (None, None),
            (Some("sample.png".to_owned()), None),
            (None, Some(iris::Recipe::seeded(42))),
        ] {
            let mut stage = crate::session::test_stage(
                [880., 660.],
                Rc::new(move |w, item, root| {
                    iris::install(w);
                    let hub = w.ext::<iris::Hub>().unwrap();
                    hub.owner.replace("rme".into());
                    hub.looks.borrow_mut().insert(
                        "rfiote".into(),
                        iris::Appearance {
                            portrait: portrait.clone(),
                            ..Default::default()
                        },
                    );
                    let panel = Panel::new(w, item, "", "", "");
                    let base = look::column(w, root, 8.);
                    let state = w.memo(|_| json!({}));
                    let photo = source.clone();
                    let pictured = w.memo(move |_| photo.clone());
                    header(
                        &panel,
                        w,
                        base,
                        "rfiote",
                        state,
                        pictured,
                        Rc::new(Cell::new(NIL)),
                    );
                    panel.studio.mount(w, root, base);
                }),
            );
            stage.click(Role::Button, "Picture of rfiote").unwrap();
            stage.click(Role::Button, "Iridescence Generator").unwrap();
            assert!(stage.find(Role::Button, "Apply…").is_some());
        }
    }

    #[test]
    fn closing_a_fiote_returns_to_the_list_that_opened_it() {
        use crate::session::{Page, Section, settings};
        let _stage = crate::session::test_stage(
            [880., 660.],
            Rc::new(|w, item, _| {
                let panel = Panel::new(w, item, "design", "", "");
                for section in [Section::Fiotes, Section::General] {
                    panel.open_page(w, Page::Settings(section));
                    settings::open_fiote(&panel, w, "design");
                    assert_eq!(
                        w.peek(panel.settings.open).flatten().as_deref(),
                        Some("design")
                    );
                    escape(&panel, w);
                    assert!(w.peek(panel.settings.open).flatten().is_none());
                    assert_eq!(w.peek(panel.page), Some(Page::Settings(section)));
                }
            }),
        );
    }

    #[test]
    fn previous_save_timeout_cannot_dismiss_a_later_confirmation() {
        let host = Rc::new(std::cell::OnceCell::new());
        let mounted = host.clone();
        let mut stage = crate::session::test_stage(
            [640., 420.],
            Rc::new(move |w, item, root| {
                let panel = Panel::new(w, item, "design", "", "");
                let reset = w.signal(0);
                bar(&panel, w, root, "design", reset);
                assert!(mounted.set(panel.settings.saved).is_ok());
            }),
        );
        let saved = *host.get().unwrap();
        stage.w().set(saved, "Saved".into());
        stage.pump();
        let first = stage.w().next_timer().unwrap();
        stage.w().set(saved, "Saving…".into());
        stage.pump();
        assert!(stage.w().next_timer().is_none());
        stage.w().set(saved, "Saved".into());
        stage.pump();
        stage.w().run_timers(first);
        stage.pump();
        assert_eq!(stage.w().peek(saved).as_deref(), Some("Saved"));
        assert!(stage.find(Role::Label, "Save state").is_some());
        let second = stage.w().next_timer().unwrap();
        stage.w().run_timers(second);
        stage.pump();
        assert!(stage.find(Role::Label, "Save state").is_none());
    }

    #[test]
    fn narrow_context_footer_keeps_cancel_and_save_within_the_panel() {
        let mut stage = crate::session::test_stage(
            [230., 360.],
            Rc::new(|w, item, root| {
                let panel = Panel::new(w, item, "design", "", "");
                let mut draft = Draft::new(&json!({}), &json!({}), &json!({"skills":true}));
                draft.context["skills"] = false.into();
                draft.budget = "128".into();
                panel
                    .settings
                    .drafts
                    .borrow_mut()
                    .insert("design".into(), draft);
                let reset = w.signal(0);
                bar(&panel, w, root, "design", reset);
            }),
        );
        for name in ["Cancel", "Save changes"] {
            let node = stage.find(Role::Button, name).unwrap();
            let [x, _, width, _] = stage.node_rect(node).unwrap();
            assert!(x >= 0. && x + width <= 230., "{name} at {x} width {width}");
        }
        stage.click(Role::Button, "Cancel").unwrap();
        assert!(stage.find(Role::Button, "Save changes").is_none());
    }

    #[test]
    fn long_folder_names_wrap_above_their_controls() {
        let path = format!("/projects/{}/résumé", "W".repeat(96));
        for size in [[640., 660.], [260., 660.]] {
            for inherited in [false, true] {
                let folder = json!({
                    "record":"design",
                    "fiotes":[{"record":"parent","title":"Research"}],
                    "working_directory":{
                        "configured":if inherited { "" } else { path.as_str() },
                        "effective":path,
                        "source":if inherited { "parent" } else { "design" }
                    }
                });
                let expected = super::super::folder_label(&folder);
                let mut stage = crate::session::test_stage(
                    size,
                    Rc::new(move |w, item, root| {
                        let panel = Panel::new(w, item, "design", "", "");
                        let folder = folder.clone();
                        let status = w.memo(move |_| folder.clone());
                        let body = scroll(w, root);
                        touches(&panel, w, body, "design", status, &Rc::new(Cell::new(None)));
                    }),
                );
                let label = stage.find(Role::Label, &expected).unwrap();
                let [x, y, width, height] = stage.node_rect(label).unwrap();
                assert!(x >= 0. && x + width <= size[0] + 0.5);
                let chunks: Vec<_> = stage.w().rows.children(label).collect();
                let mut rendered = String::new();
                let mut wrapped = false;
                for chunk in chunks {
                    let [left, top, _, _] = stage.node_rect(chunk).unwrap();
                    let text = &stage.w().rows.text[&chunk];
                    let layout = text.layout.as_ref().unwrap();
                    assert!(left >= x - 0.5 && left + layout.width <= x + width + 0.5);
                    assert!(top >= y - 0.5 && top + layout.height <= y + height + 0.5);
                    wrapped |= top > y + 0.5;
                    rendered.push_str(&text.text);
                }
                assert!(wrapped);
                assert_eq!(rendered, expected);
                for name in ["Change", "Use parent's"] {
                    let button = stage.find(Role::Button, name);
                    if inherited && name == "Use parent's" {
                        assert!(button.is_none());
                        continue;
                    }
                    let [left, top, button_width, _] = stage.node_rect(button.unwrap()).unwrap();
                    assert!(left >= 0. && left + button_width <= size[0] + 0.5);
                    assert!(top >= y + height, "{size:?} {name} overlaps the folder");
                }
            }
        }
    }

    #[test]
    fn tall_context_section_scrolls_to_last_skill_without_covering_the_next_section() {
        for size in [[640., 660.], [260., 380.]] {
            let mut stage = crate::session::test_stage(
                size,
                Rc::new(|w, item, root| {
                    let panel = Panel::new(w, item, "design", "", "");
                    let options = json!({
                        "skills": true, "startup": ["using-skills"], "excluded": [],
                        "directories": [], "disabled_tools": []
                    });
                    panel.settings.drafts.borrow_mut().insert(
                        "design".into(),
                        Draft::new(&json!({}), &json!({}), &options),
                    );
                    let mut catalogue = json!({});
                    for i in 0..10 {
                        catalogue[format!("skill-{i}")] = json!({"description": "More guidance"});
                    }
                    catalogue["using-skills"] = json!({"description": "Use skills"});
                    let status = w.memo(move |_| {
                        json!({"context_settings": {
                            "settings": options, "inherited": true, "catalogue": catalogue
                        }})
                    });
                    let reset = w.signal(0);
                    let body = scroll(w, root);
                    closed_named(
                        w,
                        body,
                        "Context",
                        "Context for this Fiote",
                        move |w, body| context(&panel, w, body, "design", status, reset),
                    );
                    action(w, body, "After context", |_| {});
                }),
            );
            stage.click(Role::Button, "Context for this Fiote").unwrap();
            assert!(stage.wheel([12., 100.], 1.0e6));
            stage.pump();
            let after = stage.find(Role::Button, "After context").unwrap();
            let [_, next, _, _] = stage.node_rect(after).unwrap();
            for name in ["Exclude using-skills", "At startup using-skills"] {
                let check = stage.find(Role::CheckBox, name).unwrap();
                let [x, y, width, height] = stage.node_rect(check).unwrap();
                assert!(x >= 0. && x + width <= size[0], "{size:?} {name} at {x}");
                assert!(
                    y >= 0. && y + height <= next && next < size[1],
                    "{size:?} {name} at {y}, next {next}"
                );
                stage.click(Role::CheckBox, name).unwrap();
            }
        }
    }

    #[test]
    fn context_controls_stage_independent_options_and_cancel_resets_both_editors() {
        let host = Rc::new(std::cell::OnceCell::new());
        let mounted = host.clone();
        let mut stage = crate::session::test_stage(
            [1100., 800.],
            Rc::new(move |w, item, root| {
                let panel = Panel::new(w, item, "design", "", "");
                let options = json!({"skills":true,"manage":false,"directories":["/a"],"disabled_tools":["lince_sync_status"],"startup":["short"],"excluded":[]});
                panel.settings.drafts.borrow_mut().insert(
                    "design".into(),
                    Draft::new(&json!({}), &json!({}), &options),
                );
                let status = w.memo(move |_| {
                    json!({"context_settings": {
                        "settings": options, "inherited": false,
                        "catalogue": {"short":{"description":"Short guidance"}}
                    }})
                });
                let reset = w.signal(0);
                let body = look::column(w, root, 6.);
                context(&panel, w, body, "design", status, reset);
                assert!(mounted.set((panel, reset)).is_ok());
            }),
        );
        let (panel, reset) = host.get().unwrap();
        for (field, text) in [
            ("Additional skill folders", "/a|/b"),
            ("Hidden tool names", "one,two"),
        ] {
            let node = stage.find(Role::TextInput, field).unwrap();
            stage.w().set_field_text(node, text);
            stage.pump();
        }
        let edited = panel.settings.drafts.borrow()["design"].clone();
        assert_eq!(edited.context["directories"], json!(["/a", "/b"]));
        assert_eq!(edited.context["disabled_tools"], json!(["one", "two"]));
        assert_eq!(edited.changes(), ["Context"]);
        assert!(stage.find(Role::CheckBox, "Exclude short").is_some());
        let job = Job {
            panel: panel.clone(),
            record: "design".into(),
            draft: edited,
            budget: None,
            then: None,
            reset: *reset,
            configured: RefCell::default(),
            moved: RefCell::default(),
        };
        panel.settings.saving.set(true);
        fail(&job, stage.w(), "Finish the current turn.");
        stage.pump();
        assert!(!panel.settings.saving.get());
        assert!(
            stage
                .w()
                .peek(panel.settings.saved)
                .unwrap()
                .contains("Finish the current turn.")
        );
        for (field, text) in [
            ("Additional skill folders", "/a|/b"),
            ("Hidden tool names", "one,two"),
        ] {
            let node = stage.find(Role::TextInput, field).unwrap();
            assert_eq!(stage.w().field_text(node), Some(text));
        }
        discard(panel, stage.w(), "design", *reset);
        stage.pump();
        for (field, text) in [
            ("Additional skill folders", "/a"),
            ("Hidden tool names", "lince_sync_status"),
        ] {
            let node = stage.find(Role::TextInput, field).unwrap();
            assert_eq!(stage.w().field_text(node), Some(text));
        }
        assert!(
            panel.settings.drafts.borrow()["design"]
                .changes()
                .is_empty()
        );
        super::stage(panel, stage.w(), "design", |d| d.context = Value::Null);
        stage.pump();
        assert!(stage.find(Role::Button, "Keep local settings").is_some());
        assert!(stage.find(Role::CheckBox, "Use skills").is_none());
        stage.click(Role::Button, "Keep local settings").unwrap();
        assert!(stage.find(Role::CheckBox, "Use skills").is_some());
        assert!(
            panel.settings.drafts.borrow()["design"]
                .changes()
                .is_empty()
        );
    }

    #[test]
    fn context_save_acknowledges_only_the_submitted_edits() {
        let mut current = Draft::new(&json!({}), &json!({}), &json!({"skills":true}));
        current.context = json!({"skills":false});
        current.budget = "64".into();
        let sent = current.clone();
        current.context = json!({"skills":true, "startup":["another"]});
        current.budget = "128".into();
        current.saved(&sent, Some(65536), &sent.context);
        assert_eq!(current.changes(), ["Context limit", "Context"]);
        assert_eq!(current.budget, "128");
        assert_eq!(current.base_budget, "21845");
        assert_eq!(current.context["startup"], json!(["another"]));
        assert_eq!(current.base_context, sent.context);
        current.context = Value::Null;
        let sent = current.clone();
        let shared = json!({"skills":true, "startup":["using-skills"]});
        current.saved(&sent, Some(131072), &shared);
        assert!(current.changes().is_empty());
        assert_eq!(current.context, shared);
    }

    #[test]
    fn a_cached_catalog_cannot_be_selected_before_the_editor_has_a_draft() {
        let host = Rc::new(std::cell::OnceCell::new());
        let mounted = host.clone();
        let mut stage = crate::session::test_stage(
            [640., 420.],
            Rc::new(move |w, item, root| {
                let p = Panel::new(w, item, "design", "", "");
                w.set(
                    p.settings.accounts,
                    Arc::new(json!({"accounts":[{
                        "id":"work","route":"model","state":"ready","models":[{"id":"fresh"}]
                    }]})),
                );
                uses(&p, w, root, "design", Rc::new(Cell::new(NIL)));
                assert!(mounted.set(p).is_ok());
            }),
        );
        let p = host.get().unwrap();
        assert!(stage.find(Role::ComboBox, "Model").is_none());
        p.settings.drafts.borrow_mut().insert(
            "design".into(),
            Draft::new(&json!({"model":""}), &Value::Null, &Value::Null),
        );
        bump(p, stage.w());
        stage.pump();
        assert!(stage.find(Role::ComboBox, "Model").is_some());
    }

    #[test]
    fn a_manually_entered_model_is_available_until_the_account_lists_models() {
        let mut accounts =
            json!([{"id":"office","route":"model","default_model":"local-name","models":[]}]);
        let choices = crate::session::model_offers(&accounts);
        assert_eq!(choices.len(), 1);
        assert_eq!(choices[0].account, "office");
        assert_eq!(choices[0].model, "local-name");
        accounts[0]["models"] = json!([{"id":"available"}]);
        let choices = crate::session::model_offers(&accounts);
        assert_eq!(choices.len(), 1);
        assert_eq!(choices[0].model, "available");
    }

    #[test]
    fn two_accounts_offering_the_same_model_are_distinct_choices() {
        let base = json!({
            "provider":"example", "auth_method":"browser", "endpoint":"https://example.invalid/",
            "account":"personal", "model":"careful"
        });
        let mut d = Draft::new(&base, &Value::Null, &Value::Null);
        d.account = Some(model_account(&base));
        assert!(d.changes().is_empty());
        for field in ["account", "auth_method", "endpoint", "provider"] {
            let mut selected = base.clone();
            selected[field] = "another".into();
            d.account = Some(model_account(&selected));
            assert_eq!(d.changes(), ["Model"], "{field}");
            assert!(!same(&base, &selected), "{field}");
            assert!(same(&selected, &selected));
        }
    }
}
