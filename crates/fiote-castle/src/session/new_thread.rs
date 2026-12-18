//! New thread (Fiote.md, Pages): the caret is in the message and everything above it is filled
//! in, so the path is + → type → Enter. **In** is the Record the Castle came from, else the
//! Fiote's own threads; **To** starts with Automatic, then the Fiotes, each with its model and
//! thinking for this thread. Enter creates the thread and sends the text once, as any message.
//! Leaving creates nothing and keeps the draft.
use super::*;
use lince_content::{
    bus::{FieldId, SubDemand, SubId},
    reactive::Memo,
    style::Align,
    text::keys::keysym,
    vocab::Mods,
    world::FieldBinding,
};

/// Keypad Enter.
const KP_ENTER: u32 = 0xff8d;
/// The recipient that lets Lince's hierarchy choose who answers, inside the thread.
const AUTOMATIC: &str = "automatic";

/// To (and, when the person keeps the last model, each Fiote's choice) from the person's
/// defaults in Settings → Threads, once per draft: who they last wrote to here, a fixed list,
/// or nobody.
fn fill(p: &Panel, w: &World) {
    let mut fresh = p.fresh.borrow_mut();
    if fresh.ready {
        return;
    }
    fresh.ready = true;
    let d = w.peek(p.defaults).unwrap_or(Value::Null);
    let ids = |v: &Value| -> Vec<String> {
        array(v)
            .iter()
            .filter_map(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect()
    };
    let (automatic, to) = match text(&d, "include") {
        "list" => (false, ids(&d["include_list"])),
        "nobody" => (false, Vec::new()),
        _ => {
            let here = fresh.source.clone().unwrap_or_default();
            let last = &d["last_to"][here.as_str()];
            if last.is_array() {
                let all = ids(last);
                let automatic = all.iter().any(|x| x == AUTOMATIC);
                (
                    automatic,
                    all.into_iter().filter(|x| x != AUTOMATIC).collect(),
                )
            } else {
                let record = p.record.borrow().clone();
                if record.is_empty() {
                    (true, Vec::new())
                } else {
                    (false, vec![record])
                }
            }
        }
    };
    fresh.automatic = automatic;
    fresh.to = if automatic { Vec::new() } else { to };
    if text(&d, "model") == "last"
        && let Some(last) = d["last_choices"].as_object()
    {
        for (fiote, choice) in last {
            fresh
                .choices
                .entry(fiote.clone())
                .or_insert_with(|| choice.clone());
        }
    }
}

/// What a sent new thread leaves in the defaults: who it went to here, and the choices made.
fn remember(p: &Panel, w: &mut World, fresh: &Fresh) {
    let mut d = w.peek(p.defaults).unwrap_or(Value::Null);
    if !d.is_object() {
        d = json!({});
    }
    let mut to: Vec<Value> = fresh.to.iter().map(|id| Value::from(id.as_str())).collect();
    if fresh.automatic {
        to.push(AUTOMATIC.into());
    }
    let here = fresh.source.clone().unwrap_or_default();
    if !d["last_to"].is_object() {
        d["last_to"] = json!({});
    }
    d["last_to"][here.as_str()] = to.into();
    if !d["last_choices"].is_object() {
        d["last_choices"] = json!({});
    }
    for (fiote, choice) in &fresh.choices {
        d["last_choices"][fiote.as_str()] = choice.clone();
    }
    w.set(p.defaults, d);
}

/// The Fiotes this Castle knows: (record, name).
fn fiotes(s: &Value) -> Vec<(String, String)> {
    array(&s["fiotes"])
        .iter()
        .map(|f| (text(f, "record").to_owned(), text(f, "title").to_owned()))
        .filter(|(id, _)| !id.is_empty())
        .collect()
}

/// The New thread page under `body`.
pub(super) fn show(p: &Rc<Panel>, w: &mut World, body: NodeIdx, narrow: Memo<bool>) {
    fill(p, w);
    p.ask_accounts(w);
    let page = scroll_page(w, body);
    let top = w.node(
        page,
        NodeKind::Box,
        LayoutStyle::row()
            .w(Sizing::Fill(1.))
            .gap(8.)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    );
    let compact = p.compact.get();
    let drawer = w.node(top, NodeKind::Box, LayoutStyle::row(), Visual::NONE);
    let panel = p.clone();
    w.effect(move |w| {
        if w.read(narrow) && !compact {
            w.untrack(|w| sidebar::drawer_button(&panel, w, drawer, "Threads"));
        }
    });
    title(w, top, "New thread");
    let fields = look::stack(w, page);
    // Who answers and where are the person's own choices: the operator's.
    w.part_key(fields, "geist-authority");
    within(p, w, fields);
    let changed = w.signal(());
    to(p, w, fields, changed);
    let rest = look::stack(w, page);
    let panel = p.clone();
    // Only Automatic on or off changes what is below: the message is never rebuilt while a
    // Fiote or a model is chosen.
    // Automatic with "A local model decides" (Settings → Threads) is the assistant's request;
    // otherwise the message goes in the thread, where the hierarchy routes Automatic.
    let defaults = p.defaults;
    let local = w.memo(move |w| {
        w.get(changed);
        let decides = w.get(defaults)["automatic"] == "local";
        decides && panel.fresh.borrow().automatic
    });
    let panel = p.clone();
    w.effect(move |w| {
        let local = w.read(local);
        w.untrack(|w| {
            if local {
                look::label(
                    w,
                    rest,
                    look::BODY,
                    SECONDARY,
                    "A local model picks who answers",
                );
                let private = operator_group(w, rest);
                assistant::mount(&panel, w, private);
            } else {
                choices(&panel, w, rest, changed);
                message(&panel, w, rest);
            }
        });
    });
}

/// **In**: the Record the thread goes in.
fn within(p: &Rc<Panel>, w: &mut World, parent: NodeIdx) {
    let line = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row()
            .w(Sizing::Fill(1.))
            .gap(8.)
            .min_h(30.)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    );
    look::label(w, line, look::SMALL, SECONDARY, "In");
    let mut places: Vec<(Option<String>, String)> = vec![(None, "The Fiote's own threads".into())];
    let rows = w.peek(p.rows).unwrap_or_default();
    let origin = p.origin.borrow().clone();
    // The Record the Castle came from, by its title: from its threads' rows, else (a Record with
    // no thread yet) from the Record itself.
    let mut asked = None;
    if !origin.is_empty() {
        let known = rows
            .iter()
            .find(|r| r.source.as_deref() == Some(origin.as_str()))
            .map(|r| r.source_title.clone())
            .filter(|t| !t.is_empty());
        if known.is_none() {
            asked = head_of(p, w, &origin);
        }
        let name = known.unwrap_or_else(|| "The Record you came from".into());
        places.push((Some(origin), name));
    }
    for r in rows.iter() {
        if let Some(source) = &r.source
            && !places.iter().any(|(id, _)| id.as_ref() == Some(source))
        {
            let name = if r.source_title.is_empty() {
                source.clone()
            } else {
                r.source_title.clone()
            };
            places.push((Some(source.clone()), name));
        }
    }
    let names: Vec<Arc<str>> = places.iter().map(|(_, n)| Arc::from(n.as_str())).collect();
    let (panel, chosen) = (p.clone(), places.clone());
    let at = {
        let source = p.fresh.borrow().source.clone();
        places.iter().position(|(id, _)| *id == source).unwrap_or(0)
    };
    let picked = w.signal(at);
    lince_controls::dropdown(
        w,
        line,
        lince_controls::DropdownDef {
            name: "In",
            placeholder: "The Fiote's own threads",
        },
        move |w| {
            let mut names = names.clone();
            if let Some((sub, head)) = asked
                && let Some(title) = head_text(w, sub, head)
                && let Some(at) = names.get_mut(1)
            {
                *at = title;
            }
            names
        },
        move |w| Some(w.get(picked)),
        move |w, i| {
            if let Some((id, _)) = chosen.get(i) {
                panel.fresh.borrow_mut().source = id.clone();
                w.set(picked, i);
            }
        },
    );
}

/// Asks for Record `uid`'s title (its head) while the page lives: the subscription and the field.
fn head_of(p: &Panel, w: &mut World, uid: &str) -> Option<(SubId, FieldId)> {
    let head = w.schema.id("head")?;
    let sub = w.own_sub();
    let query = json!({"source":"record","where":[{"all":[{"uid_eq":uid}]}],"order":[],"limit":1})
        .to_string();
    w.open_query(
        p.item,
        sub,
        Arc::from(query),
        SubDemand {
            live: true,
            window: 0..1,
            fields: Arc::from([head]),
            keys_only: false,
        },
    );
    w.on_cleanup(move |w| w.unsubscribe(sub));
    Some((sub, head))
}

/// The title [`head_of`] asked for, once it arrived and is not blank; tracked.
fn head_text(w: &mut World, sub: SubId, head: FieldId) -> Option<Arc<str>> {
    let keys = w.sub_keys(sub);
    let record = w.sub_record(sub, *keys.first()?)?;
    let title = w.cell(record, head).display();
    (!title.trim().is_empty()).then_some(title)
}

/// **To**: Automatic first, then each Fiote; Automatic alone, or any Fiotes.
fn to(p: &Rc<Panel>, w: &mut World, parent: NodeIdx, changed: Signal<()>) {
    let line = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::wrap()
            .w(Sizing::Fill(1.))
            .gaps(6., 4.)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    );
    let panel = p.clone();
    let roster = w.memo(move |w| {
        w.get(panel.redraw);
        let data = panel.data.borrow().clone();
        data.map(|s| fiotes(&s.visible)).unwrap_or_default()
    });
    let panel = p.clone();
    w.effect(move |w| {
        let roster = w.read(roster);
        w.get(changed);
        w.untrack(|w| {
            look::label(w, line, look::SMALL, SECONDARY, "To");
            let automatic = panel.fresh.borrow().automatic;
            let q = panel.clone();
            chip(w, line, "Automatic", automatic, move |w| {
                let mut fresh = q.fresh.borrow_mut();
                fresh.automatic = !fresh.automatic;
                fresh.to.clear();
                drop(fresh);
                w.notify(changed.id);
            });
            for (id, name) in roster {
                let on = !automatic && panel.fresh.borrow().to.contains(&id);
                let q = panel.clone();
                chip(w, line, &name, on, move |w| {
                    let mut fresh = q.fresh.borrow_mut();
                    fresh.automatic = false;
                    if let Some(i) = fresh.to.iter().position(|x| *x == id) {
                        fresh.to.remove(i);
                    } else {
                        fresh.to.push(id.clone());
                    }
                    drop(fresh);
                    w.notify(changed.id);
                });
            }
            let nobody = !automatic && panel.fresh.borrow().to.is_empty();
            let said = if automatic {
                "Lince picks who answers"
            } else if nobody {
                "No Fiote will answer"
            } else {
                ""
            };
            if !said.is_empty() {
                look::label(w, line, look::SMALL, SECONDARY, said);
            }
        });
    });
}

/// A choice that is on or off, its state in its look and its semantics.
fn chip(w: &mut World, parent: NodeIdx, name: &str, on: bool, f: impl Fn(&mut World) + 'static) {
    let rest = Visual {
        fill: if on { look::faded(look::ACCENT, 72) } else { 0 },
        radius: look::RADIUS,
        ..Visual::NONE
    };
    let n = w.label(
        parent,
        look::button_layout(),
        look::text(look::BODY, look::INK),
        name,
    );
    w.set_visual(n, rest);
    look::make_button(w, n, Some(name.into()), f);
    look::hover_visual(
        w,
        n,
        rest,
        Visual {
            fill: look::HOVER_TINT,
            ..rest
        },
    );
    w.semantics(
        n,
        Semantics {
            role: Role::Button,
            name: Some(name.into()),
            checked: Some(on),
            ..Default::default()
        },
    );
}

/// Every model this computer's accounts offer: (account, model, its name).
fn offered(accounts: &Value) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    for a in array(accounts) {
        for m in array(&a["models"]) {
            let id = text(m, "id");
            let name = match text(m, "name") {
                "" => id,
                name => name,
            };
            out.push((
                text(a, "id").to_owned(),
                id.to_owned(),
                format!("{name} · {}", text(a, "provider_label")),
            ));
        }
    }
    out
}

/// One line per Fiote in To: its model and thinking in this thread, another model from the
/// accounts, and "Use for {name} from now on" once one is chosen.
fn choices(p: &Rc<Panel>, w: &mut World, parent: NodeIdx, changed: Signal<()>) {
    let lines = look::stack(w, parent);
    w.part_key(lines, "geist-authority");
    let (panel, accounts) = (p.clone(), p.accounts);
    w.effect(move |w| {
        let accounts = w.get(accounts);
        w.get(changed);
        w.get(panel.redraw);
        let data = panel.data.borrow().clone();
        let roster = data.map(|s| fiotes(&s.visible)).unwrap_or_default();
        let fresh = panel.fresh.borrow().clone();
        let all = offered(&accounts);
        w.untrack(|w| {
            for id in &fresh.to {
                let name = roster
                    .iter()
                    .find(|(r, _)| r == id)
                    .map_or(id.as_str(), |(_, n)| n.as_str())
                    .to_owned();
                let line = w.node(
                    lines,
                    NodeKind::Box,
                    LayoutStyle::row()
                        .w(Sizing::Fill(1.))
                        .gap(8.)
                        .align(Align::Start, Align::Centre),
                    Visual::NONE,
                );
                faces::face(w, line, id, &name, "", 0, true, 20.);
                let choice = fresh.choices.get(id);
                let model = choice.map(|c| text(c, "model")).unwrap_or("");
                let thinking = choice
                    .and_then(|c| c["reasoning"].as_str())
                    .unwrap_or("Automatic");
                w.label(
                    line,
                    LayoutStyle::default().w(Sizing::Fill(1.)).clip(),
                    look::text(look::BODY, look::INK),
                    &format!(
                        "{name} · {} · {thinking}",
                        if model.is_empty() { "its model" } else { model }
                    ),
                );
                if all.is_empty() {
                    continue;
                }
                let names: Vec<Arc<str>> =
                    all.iter().map(|(.., n)| Arc::from(n.as_str())).collect();
                let at = choice.and_then(|c| {
                    all.iter()
                        .position(|(a, m, _)| text(c, "account") == a && text(c, "model") == m)
                });
                let (q, fiote, list) = (panel.clone(), id.clone(), all.clone());
                lince_controls::dropdown(
                    w,
                    line,
                    lince_controls::DropdownDef {
                        name: &format!("Model for {name}"),
                        placeholder: "Its model",
                    },
                    move |_| names.clone(),
                    move |_| at,
                    move |w, i| {
                        if let Some((account, model, _)) = list.get(i) {
                            q.fresh.borrow_mut().choices.insert(
                                fiote.clone(),
                                json!({"fiote":fiote,"account":account,"model":model,
                                    "reasoning":null,"fast":false}),
                            );
                            w.notify(changed.id);
                        }
                    },
                );
                if let Some(c) = choice.filter(|c| !text(c, "model").is_empty()) {
                    let (account, model) =
                        (text(c, "account").to_owned(), text(c, "model").to_owned());
                    let fiote = id.clone();
                    panel.operator_button(
                        w,
                        line,
                        &format!("Use for {name} from now on"),
                        move |p, w| {
                            p.quiet(
                                w,
                                "UseAccount",
                                json!({"record":fiote,"account":account,"model":model}),
                                |p, w, s| {
                                    if let Some(s) = s {
                                        let saved = match text(s, "saved") {
                                            "" => "Saved",
                                            saved => saved,
                                        };
                                        w.set(p.status, saved.into());
                                    }
                                },
                            );
                        },
                    );
                }
            }
        });
    });
}

/// The message: Enter starts the thread and sends it; Shift+Enter is a new line.
fn message(p: &Rc<Panel>, w: &mut World, parent: NodeIdx) {
    let field = w.field(
        parent,
        LayoutStyle::default()
            .w(Sizing::Fill(1.))
            .min_h(76.)
            .pad(6.),
        look::field_visual(),
        look::text(look::INPUT, look::INK),
        FieldBinding::Local,
        true,
    );
    w.semantics(
        field,
        Semantics {
            role: Role::TextInput,
            name: Some("Message".into()),
            ..Default::default()
        },
    );
    p.message.set(field);
    let draft = p.fresh.borrow().text.clone();
    if !draft.is_empty() {
        w.set_field_text(field, &draft);
    }
    let sending = Rc::new(Cell::new(false));
    let (panel, busy) = (p.clone(), sending.clone());
    w.rows.handlers.entry(field).or_default().key_mods = Some(Rc::new(
        move |w: &mut World, _: NodeIdx, ks: u32, mods: Mods, repeat: bool| {
            if !matches!(ks, keysym::RETURN | KP_ENTER) || mods.has(Mods::SHIFT) {
                return false;
            }
            if repeat || w.fields.get(&field).is_some_and(|f| f.field.is_composing()) {
                return true;
            }
            send(&panel, w, field, &busy);
            true
        },
    ));
    // Under the message: + at the left, Send at the right.
    let row = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row()
            .w(Sizing::Fill(1.))
            .gap(8.)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    );
    tools(p, w, row);
    w.node(
        row,
        NodeKind::Box,
        LayoutStyle::default().w(Sizing::Fill(1.)),
        Visual::NONE,
    );
    let (panel, busy) = (p.clone(), sending);
    look::button(w, row, "Send", move |w| send(&panel, w, field, &busy));
    let panel = p.clone();
    w.on_cleanup(move |w| {
        if let Some(text) = w.field_text(field) {
            panel.fresh.borrow_mut().text = text.to_owned();
        }
    });
    // The caret is in the message, unless the person is in Search or going there (Ctrl+F).
    let search = p.search.get();
    if p.refocus.get() != Refocus::Search && w.focus.map(|f| f.1) != Some(search) {
        w.set_focus(Some(field));
    }
}

/// **+** under the message, as in a thread's composer: what can go with a message before its
/// thread exists. Files, steps and questions join the thread's own composer once it starts.
fn tools(p: &Rc<Panel>, w: &mut World, row: NodeIdx) {
    let anchor = Rc::new(Cell::new(lince_content::rows::NIL));
    let expanded = move |w: &mut World, n: NodeIdx, open: bool| {
        if w.rows.is_live(n) {
            w.semantics(
                n,
                Semantics {
                    role: Role::Button,
                    name: Some("Message tools".into()),
                    expanded: Some(open),
                    ..Default::default()
                },
            );
        }
    };
    let (panel, at) = (p.clone(), anchor.clone());
    let plus = plain(w, row, "+", move |w| {
        let n = at.get();
        let p = panel.clone();
        let build = move |w: &mut World, root: NodeIdx, close: &Rc<dyn Fn(&mut World)>| {
            let col = w.node(
                root,
                NodeKind::Box,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.))
                    .h(Sizing::Fill(1.))
                    .pad(8.)
                    .gap(8.)
                    .clip(),
                look::floating_visual(),
            );
            // The microphone is the person's own.
            let c = close.clone();
            p.operator_button(w, col, "Voice conversation", move |p, w| {
                c(w);
                p.start_conversation(w);
            });
            look::paragraph(
                w,
                col,
                look::SMALL,
                SECONDARY,
                "Files, steps and questions go in once the thread starts.",
            );
            col
        };
        let popup = popover(
            w,
            n,
            "Message tools",
            [280., 120.],
            build,
            Some(Rc::new(move |w: &mut World| expanded(w, n, false))),
        );
        expanded(w, n, popup.is_some());
    });
    anchor.set(plus);
    expanded(w, plus, false);
    w.rows.handlers.entry(plus).or_default().tooltip = Some("Message tools".into());
}

/// Creates the thread with its recipients and choices, then shows it; its first message goes
/// from its composer, once.
fn send(p: &Rc<Panel>, w: &mut World, field: NodeIdx, busy: &Rc<Cell<bool>>) {
    let typed = w.field_text(field).unwrap_or_default().trim().to_owned();
    if typed.is_empty() {
        w.set(p.status, "Write the first message".into());
        return;
    }
    let fresh = p.fresh.borrow().clone();
    if busy.replace(true) {
        return;
    }
    let mut recipients: Vec<Value> = fresh
        .to
        .iter()
        .map(|id| json!({"id":id,"mode":"always"}))
        .collect();
    if fresh.automatic {
        recipients = vec![json!({"id":AUTOMATIC,"mode":"always"})];
    }
    let choices: Vec<Value> = fresh
        .choices
        .iter()
        .filter(|(id, _)| fresh.to.contains(id))
        .map(|(_, c)| c.clone())
        .collect();
    w.set(p.status, "Starting the thread…".into());
    let busy = busy.clone();
    let source = fresh.source.clone();
    p.quiet(
        w,
        "NewThread",
        json!({"source":source,"title":first_words(&typed),"recipients":recipients,
            "choices":choices}),
        move |p, w, s| {
            busy.set(false);
            let Some(s) = s else { return };
            let Some(thread) = s["opened_thread"].as_str().filter(|t| !t.is_empty()) else {
                w.set(p.status, "The thread was not started".into());
                return;
            };
            remember(p, w, &fresh);
            {
                let mut fresh = p.fresh.borrow_mut();
                fresh.text.clear();
                fresh.choices.clear();
                fresh.ready = false;
            }
            if w.rows.is_live(field) {
                w.set_field_text(field, "");
            }
            p.first.replace(Some((thread.to_owned(), typed)));
            w.set(p.status, "".into());
            p.open_thread(w, &source.unwrap_or_default(), thread);
        },
    );
}
