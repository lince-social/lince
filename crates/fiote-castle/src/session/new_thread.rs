use super::*;
use lince_content::{
    bus::{FieldId, SubDemand, SubId},
    reactive::Memo,
    style::Align,
    text::keys::keysym,
    vocab::Mods,
};
use lince_controls::icon::Icon;

const KP_ENTER: u32 = 0xff8d;
const AUTOMATIC: &str = "automatic";
pub(super) const CHOOSE_RECIPIENT: &str =
    "A saved Actor is unavailable. Review participants before sending.";
const CHOOSE_SOURCE: &str = "The saved Record is unavailable. Choose where to start this thread.";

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

fn fiotes(s: &Value) -> Vec<(String, String)> {
    array(&s["fiotes"])
        .iter()
        .map(|f| (text(f, "record").to_owned(), text(f, "title").to_owned()))
        .filter(|(id, _)| !id.is_empty())
        .collect()
}

fn ready(s: &Value, id: &str) -> Option<bool> {
    array(&s["fiotes"])
        .iter()
        .find(|f| text(f, "record") == id)
        .and_then(|f| f["dashboard"]["ready"].as_bool())
}

pub(super) fn recipient<'a>(fresh: &'a Fresh, status: &'a Value) -> Option<&'a str> {
    if fresh.automatic {
        let id = text(&status["intake"], "record");
        return (!id.is_empty()).then_some(id);
    }
    if !fresh.focused_fiote.is_empty() && fresh.to.contains(&fresh.focused_fiote) {
        return Some(&fresh.focused_fiote);
    }
    fresh
        .to
        .iter()
        .find(|id| {
            array(&status["fiotes"])
                .iter()
                .any(|f| text(f, "record") == *id)
        })
        .or_else(|| (fresh.to.len() == 1).then(|| &fresh.to[0]))
        .map(String::as_str)
}

pub(super) fn dashboards(p: &Rc<Panel>, w: &mut World, changed: Option<Signal<()>>) {
    let root = w.signal(String::new());
    let panel = p.clone();
    let target = w.memo(move |w| {
        if let Some(changed) = changed {
            w.get(changed);
            w.get(panel.redraw);
            let current = panel.data.borrow();
            let status = current.as_ref().map_or(&Value::Null, |s| &s.visible);
            let fresh = panel.fresh.borrow();
            if let Some(id) = recipient(&fresh, status)
                && (fresh.automatic
                    || array(&status["fiotes"])
                        .iter()
                        .any(|f| text(f, "record") == id))
            {
                return id.to_owned();
            }
        }
        w.get(root)
    });
    let panel = p.clone();
    w.effect(move |w| {
        let record = w.read(target);
        let (asked, dashboards) = (record.clone(), panel.dashboards);
        w.untrack(|w| {
            settings::parts::watch(&panel, w, &record, false, move |w, reply| {
                if matches!(&reply, Err(e) if &**e == MISSING_FIOTE) {
                    w.set(root, String::new());
                    w.set(dashboards, None);
                } else if let Ok(s) = reply {
                    let named = text(&s.visible, "record").to_owned();
                    if asked.is_empty() && !named.is_empty() {
                        w.set(root, named);
                    } else {
                        w.set(dashboards, Some(s));
                    }
                }
            });
        });
    });
}

pub(super) fn show(p: &Rc<Panel>, w: &mut World, body: NodeIdx, narrow: Memo<bool>) {
    fill(p, w);
    p.ask_accounts(w);
    let changed = w.signal(());
    dashboards(p, w, Some(changed));
    let body = participants::split(p, w, body, Some(changed));
    let page = conversation::shell(w, body);
    let (top, heading) = conversation::thread_header(p, w, page, narrow, Some(changed));
    let initial = p.fresh.borrow().title.clone();
    let title_holder = holder(w, heading);
    let title_field = look::input(
        w,
        title_holder,
        LayoutStyle::default().w(Sizing::Fill(1.)).min_h(30.).clip(),
        "Thread title",
        &initial,
        256,
    );
    w.set_visual(title_field, Visual::NONE);
    placeholder(
        w,
        title_holder,
        title_field,
        look::tr_text("New thread"),
        look::text(look::TITLE, look::INK),
        [0.; 4],
    );
    let panel = p.clone();
    w.effect(move |w| {
        if let Some((value, _)) = w.field_value(title_field) {
            panel.fresh.borrow_mut().title = value.to_string();
        }
    });
    w.part_key(heading, "geist-authority");
    let choose_record = w.signal(false);
    let panel = p.clone();
    more_button(w, top, "Thread menu", move |w| {
        let panel = panel.clone();
        popover(
            w,
            title_field,
            look::tr_text("New thread"),
            [245., 200.],
            move |w, root, close| {
                let menu = w.node(
                    root,
                    NodeKind::Scroll,
                    look::column_layout()
                        .h(Sizing::Fill(1.))
                        .scroll_y()
                        .gap(4.)
                        .pad(6.),
                    popover_look(),
                );
                let done = close.clone();
                option_button(w, menu, "Rename", move |w| {
                    done(w);
                    w.focus_field(title_field);
                });
                let (p, done) = (panel.clone(), close.clone());
                option_button(w, menu, "Thread defaults", move |w| {
                    done(w);
                    p.open_page(w, Page::Settings(Section::Threads));
                });
                let (p, done) = (panel.clone(), close.clone());
                option_button(w, menu, "Configure Fiotes", move |w| {
                    done(w);
                    p.open_page(w, Page::Settings(Section::Fiotes));
                });
                let disabled = w.signal(true);
                let call = look::guarded_button(w, menu, "Call", disabled, |_| {});
                w.rows.handlers.entry(call).or_default().tooltip =
                    Some("Send a message before starting a call".into());
                menu
            },
            None,
        );
    });
    let timeline = w.node(
        page,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fill(1.))
            .clip(),
        Visual::NONE,
    );
    w.semantics(
        timeline,
        Semantics {
            role: Role::Group,
            name: Some("Conversation".into()),
            ..Default::default()
        },
    );
    if let Some(lynx) = w.ext::<lince_component_hosts::RestingLynx>() {
        (lynx.0)(w, timeline);
    }
    let slot = look::column(w, page, 0.);
    let panel = p.clone();
    let show_source = w.memo(move |w| {
        w.get(changed);
        w.get(choose_record) || panel.fresh.borrow().source.is_some()
    });
    let panel = p.clone();
    w.effect(move |w| {
        if w.read(show_source) {
            w.untrack(|w| within(&panel, w, slot, changed, choose_record));
        }
    });
    let controls = w.node(
        page,
        NodeKind::Scroll,
        LayoutStyle::column().w(Sizing::Fill(1.)).scroll_y(),
        Visual::NONE,
    );
    let item = p.item;
    w.effect(move |w| {
        let height = (w.item_size(item)[1] * 0.35).max(72.);
        let mut layout = LayoutStyle::column().w(Sizing::Fill(1.)).scroll_y();
        layout.max[1] = height;
        w.set_layout(controls, layout);
    });
    let options = w.signal(false);
    let panel = p.clone();
    let visible = w.memo(move |w| {
        w.get(changed);
        w.get(options) && !participants::fiotes(&panel, w, Some(changed)).is_empty()
    });
    let panel = p.clone();
    w.effect(move |w| {
        if w.read(visible) {
            w.untrack(|w| answers(&panel, w, controls, changed, narrow))
        }
    });
    let composer = w.node(
        page,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.)).gap(4.),
        Visual::NONE,
    );
    let adding = w.signal(false);
    add_panel(p, w, composer, adding, changed, choose_record);
    let rest = look::stack(w, composer);
    let panel = p.clone();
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
                let private = operator_group(w, rest);
                assistant::mount(&panel, w, private);
            } else {
                message(&panel, w, rest, adding, changed, options, choose_record);
            }
        });
    });
}

fn within(
    p: &Rc<Panel>,
    w: &mut World,
    parent: NodeIdx,
    changed: Signal<()>,
    choosing: Signal<bool>,
) {
    let line = captioned(w, parent, "In");
    let mut places: Vec<(Option<String>, String)> = vec![(None, "No linked Record".into())];
    let rows = w.peek(p.rows).unwrap_or_default();
    let origin = p.origin.borrow().clone();
    let selected = p.fresh.borrow().source.clone();
    let origin = if origin.is_empty() {
        selected.clone().unwrap_or_default()
    } else {
        origin
    };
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
        places.push((Some(origin.clone()), name));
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
    if let Some((sub, _)) = asked {
        let panel = p.clone();
        w.effect(move |w| {
            w.get(changed);
            let missing = source_missing(w, sub);
            let mut fresh = panel.fresh.borrow_mut();
            let invalid = fresh.source.as_deref() == Some(origin.as_str()) && missing;
            if invalid != fresh.missing_source {
                fresh.missing_source = invalid;
                if invalid {
                    w.set(panel.status, CHOOSE_SOURCE.into());
                } else if w.peek(panel.status).as_deref() == Some(CHOOSE_SOURCE) {
                    w.set(panel.status, "".into());
                }
            }
        });
    }
    let (panel, chosen) = (p.clone(), places.clone());
    let at = {
        let source = p.fresh.borrow().source.clone();
        places.iter().position(|(id, _)| *id == source).unwrap_or(0)
    };
    let picked = w.signal(at);
    let combo = lince_controls::dropdown(
        w,
        line,
        lince_controls::DropdownDef {
            name: "In",
            placeholder: "No linked Record",
        },
        move |w| {
            let mut names = names.clone();
            if let Some((sub, head)) = asked
                && let Some(at) = names.get_mut(1)
            {
                if source_missing(w, sub) {
                    *at = "Unavailable Record".into();
                } else if let Some(title) = head_text(w, sub, head) {
                    *at = title;
                }
            }
            names
        },
        move |w| Some(w.get(picked)),
        move |w, i| {
            if let Some((id, _)) = chosen.get(i) {
                let mut f = panel.fresh.borrow_mut();
                f.source = id.clone();
                f.missing_source = false;
                drop(f);
                w.set(choosing, false);
                if w.peek(panel.status).as_deref() == Some(CHOOSE_SOURCE) {
                    w.set(panel.status, "".into())
                }
                w.set(picked, i);
                w.notify(changed.id);
            }
        },
    );
    quiet_combo(w, combo);
    let panel = p.clone();
    icon_plain(w, line, Icon::Close, "Unlink Record", move |w| {
        let mut f = panel.fresh.borrow_mut();
        f.source = None;
        f.missing_source = false;
        drop(f);
        w.set(choosing, false);
        if w.peek(panel.status).as_deref() == Some(CHOOSE_SOURCE) {
            w.set(panel.status, "".into())
        }
        w.notify(changed.id);
    });
}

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

fn source_missing(w: &mut World, sub: SubId) -> bool {
    w.sub_keys(sub).is_empty()
        && w.store.subs.get(&sub).is_some_and(|s| {
            s.rev > 0 && !s.catching_up && !s.paused && !s.reissued && s.closed.is_none()
        })
}

fn head_text(w: &mut World, sub: SubId, head: FieldId) -> Option<Arc<str>> {
    let keys = w.sub_keys(sub);
    let record = w.sub_record(sub, *keys.first()?)?;
    let title = w.cell(record, head).display();
    (!title.trim().is_empty()).then_some(title)
}

fn answers(p: &Rc<Panel>, w: &mut World, parent: NodeIdx, changed: Signal<()>, narrow: Memo<bool>) {
    let item = p.item;
    let stacked = w.memo(move |w| {
        let sidebar = if w.read(narrow) { 0. } else { SIDEBAR };
        w.item_size(item)[0] - sidebar < 600.
    });
    let lines = look::stack(w, parent);
    w.part_key(lines, "geist-authority");
    let panel = p.clone();
    w.effect(move |w| {
        let accounts = w.get(panel.accounts);
        let dashboards = w.get(panel.dashboards);
        w.get(changed);
        w.get(panel.redraw);
        let data = panel.data.borrow().clone();
        let roster = data
            .as_ref()
            .map(|s| fiotes(&s.visible))
            .unwrap_or_default();
        let fresh = panel.fresh.borrow().clone();
        let all = model_offers(&accounts);
        let stacked = w.read(stacked);
        w.untrack(|w| {
            let Some(id) = recipient(&fresh,data.as_ref().map_or(&Value::Null,|s|&s.visible)) else {return};
            if let Some((id,name))=roster.iter().find(|(r,_)|r==id) {
                let one = look::column(w, lines, 4.);
                let line = w.node(
                    one,
                    NodeKind::Box,
                    LayoutStyle::row()
                        .w(Sizing::Fill(1.))
                        .gap(8.)
                        .min_h(30.)
                        .align(Align::Start, Align::Centre),
                    Visual::NONE,
                );
                let photo = faces::face(w, line, id, &name, "", 0, true, 20.);
                panel.actor_link(w, photo, id, &name, true);
                let speaker = w.node(
                    line,
                    NodeKind::Box,
                    LayoutStyle::column()
                        .w(if stacked {
                            Sizing::Fill(1.)
                        } else {
                            Sizing::Fixed(124.)
                        })
                        .clip(),
                    Visual::NONE,
                );
                words(
                    w,
                    speaker,
                    LayoutStyle::default().w(Sizing::Fill(1.)).clip(),
                    look::text(look::BODY, look::INK),
                    &name,
                );
                panel.actor_link(w, speaker, id, &name, true);
                let choice = fresh.choices.get(id);
                let saved = dashboards
                    .as_ref()
                    .map(|s| array(&s.visible["fiotes"]))
                    .unwrap_or_default();
                let selected =
                    ThreadModel::resolve(&accounts, saved, id, choice.unwrap_or(&Value::Null));
                let at = selected.index(&all);
                let thinking = selected.reasoning.as_deref();
                if thinking.is_some() || at.is_some_and(|i| !all[i].levels.is_empty()) {
                    words(
                        w,
                        speaker,
                        LayoutStyle::default().w(Sizing::Fill(1.)).clip(),
                        look::text(look::SMALL, SECONDARY),
                        &format!("{} thinking", thinking.unwrap_or("Automatic")),
                    );
                }
                let model_row = if stacked { one } else { line };
                if all.is_empty() && !array(&accounts).iter().any(|a| text(a, "route") == "model") {
                    words(
                        w,
                        model_row,
                        LayoutStyle::default().w(Sizing::Fill(1.)).clip(),
                        look::text(look::BODY, SECONDARY),
                        if selected.model.is_empty() {
                            "Its model"
                        } else {
                            &selected.model
                        },
                    );
                } else {
                    let (q, fiote) = (panel.clone(), id.clone());
                    thread_model_picker(
                        &panel,
                        w,
                        model_row,
                        &name,
                        &selected,
                        &all,
                        move |w, offer| {
                            q.fresh.borrow_mut().choices.insert(
                                fiote.clone(),
                                json!({"fiote":fiote,"account":offer.account,"model":offer.model,
                                "reasoning":null,"fast":false}),
                            );
                            w.notify(changed.id);
                        },
                    );
                }
                if let Some(model)=at.map(|index|&all[index]) && (!model.levels.is_empty()||model.fast){
                    let options=look::row(w,one,look::COLUMN_GAP);
                    let base=json!({"fiote":id,"account":model.account,"model":model.model,"reasoning":selected.reasoning,"fast":selected.fast});
                    let update=|key:&'static str|{
                        let (q,fiote,base)=(panel.clone(),id.clone(),base.clone());
                        move|w:&mut World,value:Value|{
                            let mut choice=base.clone();
                            choice[key]=value;
                            q.fresh.borrow_mut().choices.insert(fiote.clone(),choice);
                            w.notify(changed.id);
                        }
                    };
                    if !model.levels.is_empty(){
                        let levels=model.levels.clone();
                        let names=std::iter::once(Arc::<str>::from("Automatic")).chain(levels.iter().map(|s|Arc::from(s.as_str()))).collect::<Vec<_>>();
                        let index=levels.iter().position(|s|Some(s.as_str())==thinking).map_or(0,|i|i+1);
                        let choose=update("reasoning");
                        settings::parts::combo(w,options,"Reasoning effort","Automatic",move |_|names.clone(),move |_|Some(index),move|w,i|choose(w,json!(i.checked_sub(1).and_then(|j|levels.get(j)))));
                    }
                    if model.fast{
                        let speed=update("fast");
                        let fast=selected.fast;
                        plain(w,options,if fast{"Use standard speed"}else{"Use fast replies"},move|w|speed(w,json!(!fast)));
                    }
                }
                let chat_only = fresh.chat_only.contains(id);
                if !chat_only && w.cell_source(panel.item).is_none() && dashboards.as_ref().is_some_and(|s|text(&s.visible,"record")==id && !s.visible["agent"].is_object()){
                    let folders=look::wrap_row(w,one);
                    let (q,uid)=(panel.clone(),id.clone());
                    let choose=lince_sync::chooser(w,panel.item,lince_content::vocab::FileMode::Read,lince_content::vocab::FileScope::Folder,move|w,grant,name|{
                        let name=name.replace(['\r','\n','[',']']," ");
                        q.fresh.borrow_mut().folders.insert(uid.clone(),format!("{name} [{grant}]"));
                        w.notify(changed.id);
                    });
                    let location=fresh.folders.get(id).and_then(|v|v.split(" [").next()).unwrap_or("Choose folder");
                    let directory=plain(w,folders,location,choose);
                    look::tip(w,directory,"This thread only. Allows edits and offline commands.",false);
                    if fresh.folders.contains_key(id){
                        let (q,uid)=(panel.clone(),id.clone());
                        plain(w,folders,"Use default folder",move|w|{
                            q.fresh.borrow_mut().folders.remove(&uid);
                            w.notify(changed.id);
                        });
                    }
                }
                if chat_only || uses_model(&accounts, id) {
                    let (q, fiote) = (panel.clone(), id.clone());
                    chat_only_button(w, line, &name, chat_only, move |w| {
                        let mut draft = q.fresh.borrow_mut();
                        if chat_only {
                            draft.chat_only.remove(&fiote);
                        } else {
                            draft.chat_only.insert(fiote.clone());
                        }
                        drop(draft);
                        w.notify(changed.id);
                    });
                }
                if let Some(c) = choice.filter(|c| !text(c, "model").is_empty()) {
                    let (account, model) =
                        (text(c, "account").to_owned(), text(c, "model").to_owned());
                    let fiote = id.clone();
                    panel.operator_button(
                        w,
                        one,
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

pub(super) fn provider_notice(p: &Rc<Panel>, w: &mut World, parent: NodeIdx) {
    let panel = p.clone();
    let panel_dashboards = p.dashboards;
    let blocked = p.blocked;
    w.effect(move |w| {
        let Some((id, name)) = w.get(blocked) else {
            return;
        };
        w.untrack(|w| {
            let row = look::wrap_row(w, parent);
            look::label(
                w,
                row,
                look::SMALL,
                SECONDARY,
                &format!("{name} needs a provider."),
            );
            Lacks {
                provider: true,
                off: false,
                model: false,
            }
            .repairs(&panel, w, row, &id, &name, false);
            icon_plain(w, row, Icon::Close, "Dismiss provider setup", move |w| {
                w.set(blocked, None)
            });
        });
    });
    w.effect(move |w| {
        if let Some((id, _)) = w.get(blocked)
            && w.get(panel_dashboards)
                .as_ref()
                .is_some_and(|s| ready(&s.visible, &id) == Some(true))
        {
            w.set(blocked, None);
        }
    });
}

fn notice(p: &Panel, w: &mut World, id: String, status: &Value) {
    let name = array(&status["fiotes"])
        .iter()
        .find(|f| text(f, "record") == id)
        .map(|f| text(f, "title"))
        .filter(|name| !name.is_empty())
        .or_else(|| {
            (text(&status["intake"], "record") == id)
                .then(|| text(&status["intake"], "title"))
                .filter(|s| !s.is_empty())
        })
        .unwrap_or(&id)
        .to_owned();
    w.set(p.blocked, Some((id, name)));
}

fn message(
    p: &Rc<Panel>,
    w: &mut World,
    parent: NodeIdx,
    adding: Signal<bool>,
    changed: Signal<()>,
    options: Signal<bool>,
    choose_record: Signal<bool>,
) {
    provider_notice(p, w, parent);
    let status = status_bar::draft(p, w, parent, changed, options, choose_record);
    let context = w.node(
        status,
        NodeKind::Box,
        LayoutStyle::row().align(Align::End, Align::Centre),
        Visual::NONE,
    );
    let defaults = p.defaults;
    settings::parts::only_when(w, context, move |w| {
        w.get(defaults)["show_context"] != false
    });
    let (holder, row) = look::message_box(w, parent);
    plus(w, row, adding);
    let style = look::text(look::INPUT, look::INK);
    let pad = FIELD_PAD;
    let layout = LayoutStyle {
        padding: pad,
        ..LayoutStyle::default().w(Sizing::Fill(1.)).clip()
    };
    let field = look::scrolling_input(w, holder, layout, Visual::NONE, style, 160.);
    follow_height(w, field, layout);
    w.semantics(
        field,
        Semantics {
            role: Role::TextInput,
            name: Some("Message".into()),
            ..Default::default()
        },
    );
    p.message.set(field);
    meter::mount(
        p,
        w,
        context,
        parent,
        Rc::new(move |w| {
            let Some(field) = w.fields.get(&field) else {
                return 0;
            };
            let (changed, bytes) = (field.changed, field.field.text().len());
            w.track_signal(changed);
            bytes
        }),
        Some(changed),
    );
    let draft = p.fresh.borrow().text.clone();
    if !draft.is_empty() {
        w.set_field_text(field, &draft);
    }
    let pending = w.signal(None::<(String, Fresh)>);
    let panel = p.clone();
    let submit = move |w: &mut World| {
        let typed = w.field_text(field).unwrap_or_default().trim().to_owned();
        if typed.is_empty() && panel.fresh.borrow().files.is_empty() {
            w.set(panel.status, "Write the first message".into());
            return;
        }
        w.set(panel.blocked, None);
        w.set(pending, Some((typed, panel.fresh.borrow().clone())));
    };
    let panel = p.clone();
    let busy = p.starting.clone();
    w.effect(move |w| {
        let Some((typed, fresh)) = w.get(pending) else {
            return;
        };
        let accounts = w.get(panel.accounts);
        let dashboards = w.get(panel.dashboards);
        if !fresh.automatic && !fresh.to.is_empty() {
            w.get(panel.redraw);
            let actors = w.get(panel.directory);
            let data = panel.data.borrow();
            let Some(roster) = data
                .as_ref()
                .or(dashboards.as_ref())
                .and_then(|s| s.visible["fiotes"].as_array())
            else {
                return;
            };
            if fresh.to.iter().any(|id| {
                !roster.iter().any(|f| text(f, "record") == id)
                    && !actors.iter().any(|a| a.id == *id)
            }) {
                w.set(pending, None);
                w.set(panel.status, CHOOSE_RECIPIENT.into());
                return;
            }
        }
        if fresh.missing_source {
            w.set(pending, None);
            w.set(panel.status, CHOOSE_SOURCE.into());
            return;
        }
        let references = references(w, &typed);
        let status = dashboards.as_ref().map(|s| &s.visible);
        let next = first_message(&fresh, &accounts, status, &references);
        if next == FirstMessage::Checking {
            return;
        }
        w.untrack(|w| {
            w.set(pending, None);
            if busy.get()
                || w.peek(panel.page) != Some(Page::NewThread)
                || panel.message.get() != field
                || *panel.fresh.borrow() != fresh
                || w.field_text(field).unwrap_or_default().trim() != typed
            {
                return;
            }
            if let FirstMessage::Connect(id) = next {
                notice(&panel, w, id, status.unwrap_or(&Value::Null));
            } else {
                let mut fresh = fresh;
                if fresh.automatic
                    && let Some(s) = status
                {
                    fresh.focused_fiote = text(&s["intake"], "record").to_owned();
                    panel
                        .fresh
                        .borrow_mut()
                        .focused_fiote
                        .clone_from(&fresh.focused_fiote);
                }
                send(&panel, w, field, &busy, fresh, typed);
            }
        });
    });
    let enter = submit.clone();
    w.rows.handlers.entry(field).or_default().key_mods = Some(Rc::new(
        move |w: &mut World, _: NodeIdx, ks: u32, mods: Mods, repeat: bool| {
            if !matches!(ks, keysym::RETURN | KP_ENTER) || mods.has(Mods::SHIFT) {
                return false;
            }
            if repeat || w.fields.get(&field).is_some_and(|f| f.field.is_composing()) {
                return true;
            }
            enter(w);
            true
        },
    ));
    let files = p.clone();
    send_icon(
        w,
        row,
        "Send",
        move |w| {
            w.get(changed);
            !files.fresh.borrow().files.is_empty()
                || w.field_value(field)
                    .is_some_and(|(t, _)| !t.trim().is_empty())
        },
        submit,
    );
    let panel = p.clone();
    let generation = w.peek(p.generation);
    w.on_cleanup(move |w| {
        if generation == w.peek(panel.generation)
            && let Some(text) = w.field_text(field)
        {
            panel.fresh.borrow_mut().text = text.to_owned();
        }
    });
    let search = p.search.get();
    if p.refocus.get() != Refocus::Search && w.focus.map(|f| f.1) != Some(search) {
        w.focus_field(field);
    }
}

fn plus(w: &mut World, row: NodeIdx, adding: Signal<bool>) {
    let plus = icon_plain(w, row, Icon::Paperclip, ADD, move |w| {
        let open = w.peek(adding).unwrap_or(false);
        w.set(adding, !open);
    });
    look::field_action(w, plus);
    w.effect(move |w| {
        let open = w.get(adding);
        w.semantics(
            plus,
            Semantics {
                role: Role::Button,
                name: Some(ADD.into()),
                expanded: Some(open),
                ..Default::default()
            },
        );
    });
    w.on_cleanup(move |w| {
        if w.rt.signal_alive(adding.id) {
            w.set(adding, false);
        }
    });
}

fn add_panel(
    p: &Rc<Panel>,
    w: &mut World,
    parent: NodeIdx,
    adding: Signal<bool>,
    changed: Signal<()>,
    choose_record: Signal<bool>,
) {
    let files = look::column(w, parent, look::INPUT_PAD);
    let panel = p.clone();
    w.effect(move |w| {
        w.get(changed);
        let attachments = panel.fresh.borrow().files.clone();
        w.untrack(|w| {
            for (i, file) in attachments.iter().enumerate() {
                let p = panel.clone();
                plain(w, files, &format!("{} · Remove", &file.name), move |w| {
                    let mut fresh = p.fresh.borrow_mut();
                    if i < fresh.files.len() {
                        fresh.files.remove(i);
                    }
                    drop(fresh);
                    w.notify(changed.id);
                });
            }
        })
    });
    let slot = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.)),
        Visual::NONE,
    );
    let panel = p.clone();
    w.effect(move |w| {
        if !w.get(adding) {
            return;
        }
        let p = panel.clone();
        w.untrack(|w| {
            let col = w.node(
                slot,
                NodeKind::Box,
                LayoutStyle::column().w(Sizing::Fill(1.)).pad(8.).gap(8.),
                popover_look(),
            );
            w.semantics(
                col,
                Semantics {
                    role: Role::Group,
                    name: Some(ADD.into()),
                    ..Default::default()
                },
            );
            let add = plain(w, col, "Link Record", move |w| {
                w.set(choose_record, true);
                w.set(adding, false)
            });
            look::menu_option(w, add, true);
            if let Some(host) = w.ext::<lince_component_hosts::Dictation>() {
                let q = p.clone();
                (host.0)(
                    w,
                    p.item,
                    col,
                    Rc::new(
                        move |w: &mut World, transcript: &str| -> Result<(), Arc<str>> {
                            let field = q.message.get();
                            let original =
                                w.field_text(field).ok_or("The draft is closed")?.to_owned();
                            let separator =
                                if original.is_empty() || original.ends_with(char::is_whitespace) {
                                    ""
                                } else {
                                    " "
                                };
                            w.set_field_text(field, &format!("{original}{separator}{transcript}"));
                            Ok(())
                        },
                    ),
                );
            }
            let panel = p.clone();
            lince_sync::picker(
                w,
                col,
                "Attach file",
                p.item,
                lince_content::vocab::FileMode::Read,
                lince_content::vocab::FileScope::File,
                move |w, grant, name| {
                    let name = name.rsplit(['/', '\\']).next().unwrap_or_default();
                    if name.is_empty()
                        || name.chars().any(char::is_control)
                        || matches!(name, "." | "..")
                    {
                        w.set(panel.status, "Choose a named file.".into());
                        return;
                    }
                    let panel = panel.clone();
                    let name: Arc<str> = name.into();
                    let id = w.fetch(grant, 4194305);
                    w.set(panel.status, "Reading file…".into());
                    let status = panel.status;
                    w.on_cleanup(move |w| {
                        w.cancel_fetch(id);
                        if w.peek(status).as_deref() == Some("Reading file…") {
                            w.set(status, "".into());
                        }
                    });
                    w.effect(move |w| {
                        if let Some(result) = w.fetched(id) {
                            w.untrack(|w| {
                                w.cancel_fetch(id);
                                let mut fresh = panel.fresh.borrow_mut();
                                match result {
                                    Err(reason) => w.set(panel.status, reason),
                                    Ok(bytes)
                                        if fresh.files.len() >= 16
                                            || fresh
                                                .files
                                                .iter()
                                                .map(|f| f.bytes.len())
                                                .sum::<usize>()
                                                + bytes.len()
                                                > 4194304 =>
                                    {
                                        w.set(
                                            panel.status,
                                            "Use at most 16 files totaling 4 MiB.".into(),
                                        )
                                    }
                                    Ok(bytes) => {
                                        fresh.files.push(lince_component_hosts::ThreadFile {
                                            name: name.clone(),
                                            bytes,
                                        });
                                        drop(fresh);
                                        w.notify(changed.id);
                                        w.set(panel.status, "".into());
                                        w.set(adding, false);
                                    }
                                }
                            });
                        }
                    });
                },
            );
            p.message_tools(w, col);
        });
    });
}

const ADD: &str = "Add to message";

#[derive(Debug, PartialEq)]
enum FirstMessage {
    Checking,
    Connect(String),
    Send,
}

fn references(w: &World, body: &str) -> BTreeSet<String> {
    w.ext::<MessageReferences>()
        .map_or_else(BTreeSet::new, |parse| (parse.0)(body))
}

fn first_message(
    fresh: &Fresh,
    accounts: &Value,
    dashboard: Option<&Value>,
    references: &BTreeSet<String>,
) -> FirstMessage {
    if !fresh.automatic && fresh.to.is_empty() && references.is_empty() {
        return FirstMessage::Send;
    }
    let Some(s) = dashboard else {
        return FirstMessage::Checking;
    };
    let mut targets: Vec<&str> = fresh
        .to
        .iter()
        .filter(|id| !fresh.mentioned.contains(*id))
        .map(String::as_str)
        .collect();
    let roster = array(&s["fiotes"]);
    for reference in references {
        if let Some(f) = roster
            .iter()
            .find(|f| text(f, "record") == reference || text(f, "slug") == reference)
        {
            targets.push(text(f, "record"));
        } else {
            let mut named = roster.iter().filter(|f| text(f, "title") == reference);
            if let Some(f) = named.next()
                && named.next().is_none()
            {
                targets.push(text(f, "record"));
            }
        }
    }
    if fresh.automatic && targets.is_empty() {
        targets.push(text(&s["intake"], "record"));
    }
    for id in targets {
        if id.is_empty() || !roster.iter().any(|f| text(f, "record") == id) {
            continue;
        }
        let account = fresh.choices.get(id).map_or("", |c| text(c, "account"));
        if account.is_empty() && ready(s, id) == Some(true) {
            continue;
        }
        if !accounts.is_array() {
            return FirstMessage::Checking;
        }
        let usable = array(accounts).iter().any(|a| {
            !matches!(
                text(a, "state"),
                "found" | "pending" | "sign-in-again" | "plan-unavailable"
            ) && if account.is_empty() {
                ready(s, id).is_none() && array(&a["used_by"]).iter().any(|key| key == id)
            } else {
                text(a, "id") == account
            }
        });
        if !usable {
            return FirstMessage::Connect(id.to_owned());
        }
    }
    FirstMessage::Send
}

impl Panel {
    pub fn allow_send(&self, w: &mut World, body: &str) -> bool {
        w.set(self.blocked, None);
        if self.first.borrow().is_some() {
            return true;
        }
        let data = self.data.borrow().clone();
        let Some(data) = data.filter(|_| *self.data_thread.borrow() == *self.thread.borrow())
        else {
            w.set(self.status, "Waiting for participants…".into());
            return false;
        };
        let s = &data.visible;
        let mut fresh = Fresh::default();
        for r in array(&s["recipients"]) {
            let id = text(r, "id");
            if id == AUTOMATIC {
                fresh.automatic = true;
                continue;
            }
            fresh.to.push(id.into());
            if text(r, "mode") == "mentioned" {
                fresh.mentioned.insert(id.into());
            }
        }
        for choice in array(&s["thread_choices"]) {
            fresh
                .choices
                .insert(text(choice, "fiote").into(), choice.clone());
        }
        let references = references(w, body);
        let dashboard = w.get(self.dashboards);
        let accounts = w.get(self.accounts);
        let info = dashboard.as_ref().map(|s| &s.visible);
        let result = if !fresh.automatic
            && references.is_empty()
            && fresh
                .to
                .iter()
                .all(|id| !array(&s["fiotes"]).iter().any(|a| text(a, "record") == id))
        {
            FirstMessage::Send
        } else {
            first_message(&fresh, &accounts, info, &references)
        };
        match result {
            FirstMessage::Send => {
                if w.peek(self.status).as_deref() == Some("Waiting for participants…") {
                    w.set(self.status, "".into())
                }
                true
            }
            FirstMessage::Connect(id) => {
                notice(self, w, id, info.unwrap_or(s));
                false
            }
            FirstMessage::Checking => {
                w.set(self.status, "Waiting for participants…".into());
                false
            }
        }
    }
}

fn selected(fresh: &Fresh) -> impl Iterator<Item = &String> {
    fresh
        .to
        .iter()
        .chain((fresh.automatic && !fresh.focused_fiote.is_empty()).then_some(&fresh.focused_fiote))
}

fn thread_choices(fresh: &Fresh) -> Vec<Value> {
    selected(fresh)
        .filter_map(|id| {
            let choice = fresh.choices.get(id).cloned();
            if !fresh.chat_only.contains(id) {
                return choice;
            }
            let mut choice = choice.unwrap_or_else(|| json!({"fiote":id}));
            choice["chat_only"] = true.into();
            Some(choice)
        })
        .collect()
}

fn send(
    p: &Rc<Panel>,
    w: &mut World,
    field: NodeIdx,
    busy: &Rc<Cell<bool>>,
    fresh: Fresh,
    typed: String,
) {
    busy.set(true);
    let mut recipients: Vec<Value> = fresh
        .to
        .iter()
        .map(
            |id| json!({"id":id,"mode":if fresh.mentioned.contains(id){"mentioned"}else{"always"}}),
        )
        .collect();
    if fresh.automatic {
        recipients = vec![json!({"id":AUTOMATIC,"mode":"always"})];
    }
    let title = if fresh.title.trim().is_empty() {
        if typed.is_empty() {
            fresh
                .files
                .first()
                .map(|f| f.name.to_string())
                .unwrap_or_default()
        } else {
            first_words(&typed)
        }
    } else {
        fresh.title.trim().to_owned()
    };
    let choices = thread_choices(&fresh);
    w.set(p.status, "Starting the thread…".into());
    let source = fresh.source.clone();
    let key = json!({"source":source,"recipients":recipients,"title":fresh.title.trim(),"choices":choices});
    let folders = selected(&fresh)
        .filter(|id| !fresh.chat_only.contains(*id))
        .filter_map(|id| {
            fresh
                .folders
                .get(id)
                .map(|folder| (id.clone(), folder.clone()))
        })
        .collect();
    let start = Start {
        key,
        field,
        fresh,
        typed,
        folders,
    };
    let previous = p.created.take();
    if let Some((prior, source, thread)) = previous
        && prior == start.key
    {
        return start.advance(p, w, source, thread);
    }
    p.quiet(
        w,
        "NewThread",
        json!({"source":source,"title":title,"recipients":recipients,"choices":choices}),
        move |p, w, s| {
            let Some(s) = s else {
                p.starting.set(false);
                return;
            };
            let Some(thread) = s["opened_thread"].as_str().filter(|t| !t.is_empty()) else {
                p.starting.set(false);
                w.set(p.status, "The thread was not started".into());
                return;
            };
            start.advance(p, w, text(s, "opened_source").into(), thread.into());
        },
    );
}

struct Start {
    key: Value,
    field: NodeIdx,
    fresh: Fresh,
    typed: String,
    folders: Vec<(String, String)>,
}

impl Start {
    fn advance(mut self, p: &Rc<Panel>, w: &mut World, source: String, thread: String) {
        if w.peek(p.page) != Some(Page::NewThread)
            || p.message.get() != self.field
            || *p.fresh.borrow() != self.fresh
            || w.field_text(self.field).unwrap_or_default().trim() != self.typed
        {
            p.starting.set(false);
            p.created.replace(Some((self.key, source, thread)));
            w.set(
                p.status,
                "The thread was created. Review your draft before sending.".into(),
            );
            return;
        }
        if let Some((record, directory)) = self.folders.pop() {
            p.quiet(
                w,
                "ThreadProject",
                json!({"record":record,"thread":thread,"directory":directory,"access":"commands"}),
                move |p, w, reply| {
                    if reply.is_some() {
                        self.advance(p, w, source, thread);
                    } else {
                        p.starting.set(false);
                        p.created.replace(Some((self.key, source, thread)));
                    }
                },
            );
            return;
        }
        p.starting.set(false);
        deliver(p, w, self.field, self.fresh, self.typed, &source, &thread);
    }
}

fn deliver(
    p: &Rc<Panel>,
    w: &mut World,
    field: NodeIdx,
    fresh: Fresh,
    typed: String,
    source: &str,
    thread: &str,
) {
    remember(p, w, &fresh);
    {
        let mut fresh = p.fresh.borrow_mut();
        fresh.title.clear();
        fresh.files.clear();
        fresh.text.clear();
        fresh.focused_fiote.clear();
        fresh.choices.clear();
        fresh.folders.clear();
        fresh.chat_only.clear();
        fresh.mentioned.clear();
        fresh.ready = false;
    }
    if w.rows.is_live(field) {
        w.set_field_text(field, "");
    }
    p.first
        .replace(Some((thread.to_owned(), typed, fresh.files)));
    w.set(p.status, "".into());
    p.open_thread(w, source, thread);
    w.set(p.inspected_fiote, fresh.focused_fiote);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stale_saved_recipient_blocks_pending_sends_until_the_user_chooses_again() {
        use lince_content::bus::{Body, Envelope, Receipt, Reply, Request};
        let host = Rc::new(std::cell::OnceCell::new());
        let mounted = host.clone();
        let mut stage = test_stage(
            [640., 520.],
            Rc::new(move |w, item, root| {
                let p = Panel::new(w, item, "", "", "draft");
                let defaults = json!({"include":"list","include_list":["missing"]});
                p.restore(w, "", "", false, &defaults.to_string());
                p.fresh.borrow_mut().text = "Unsent note".into();
                fill(&p, w);
                let changed = w.signal(());
                participants::entry(
                    &p,
                    w,
                    root,
                    Some(changed),
                    &Person {
                        id: "missing".into(),
                        name: "Unavailable Actor".into(),
                        kind: "unavailable".into(),
                        ..Default::default()
                    },
                    Some(true),
                );
                participants::entry(
                    &p,
                    w,
                    root,
                    Some(changed),
                    &Person {
                        id: "current".into(),
                        name: "Current Fiote".into(),
                        kind: "fiote".into(),
                        ..Default::default()
                    },
                    None,
                );
                let adding = w.signal(false);
                let options = w.signal(false);
                let choosing = w.signal(false);
                message(&p, w, root, adding, changed, options, choosing);
                assert!(mounted.set(p).is_ok());
            }),
        );
        let p = host.get().unwrap();
        let sent = |w: &World| {
            w.store
                .out
                .iter()
                .filter_map(|request| {
                    let Request::Run { spec, .. } = request else {
                        return None;
                    };
                    let value: Value = serde_json::from_str(spec.strip_prefix(PREFIX)?).ok()?;
                    value.get("NewThread").cloned()
                })
                .collect::<Vec<_>>()
        };
        stage
            .w()
            .set(p.accounts, Rc::new(json!([{"id":"connected"}])));
        stage.pump();
        stage.press(keysym::RETURN);
        stage.pump();
        assert!(sent(stage.w()).is_empty());
        p.accept(stage.w(), Arc::new(Status {
            visible: json!({"record":"current","fiotes":[{"record":"current","title":"Current Fiote"}]}),
            tokens: BTreeMap::new(),
        }));
        stage.pump();
        assert!(sent(stage.w()).is_empty());
        assert_eq!(stage.w().peek(p.status).as_deref(), Some(CHOOSE_RECIPIENT));
        assert_eq!(stage.w().field_text(p.message.get()), Some("Unsent note"));
        stage.w().set(p.dashboards,Some(Arc::new(Status{
            visible:json!({"fiotes":[{"record":"current","title":"Current Fiote","dashboard":{"ready":true}}]}),
            tokens:BTreeMap::new(),
        })));
        stage.pump();
        stage.click(Role::Button, "Current Fiote").unwrap();
        assert!(p.fresh.borrow().to.iter().any(|v| v == "missing"));
        stage.click(Role::Button, "Unavailable Actor").unwrap();
        stage.pump();
        assert!(sent(stage.w()).is_empty());
        stage.w().focus_field(p.message.get());
        stage.press(keysym::RETURN);
        stage.pump();
        let requests = sent(stage.w());
        assert_eq!(requests.len(), 1);
        assert_eq!(
            requests[0]["recipients"],
            json!([{"id":"current","mode":"always"}])
        );
        let id = stage
            .w()
            .store
            .out
            .iter()
            .find_map(|request| {
                let Request::Run { id, spec, .. } = request else {
                    return None;
                };
                spec.contains("\"NewThread\"").then_some(*id)
            })
            .unwrap();
        stage.w().set_field_text(p.message.get(), "Edited draft");
        stage.w().apply_envelope(&Envelope {
            stamp: 1,
            body: Body::Receipt(Receipt::Done {
                id,
                result: Ok(Some(Reply::new(Arc::new(Status {
                    visible: json!({"opened_thread": "created"}),
                    tokens: BTreeMap::new(),
                })))),
            }),
        });
        stage.pump();
        assert_eq!(stage.w().field_text(p.message.get()), Some("Edited draft"));
        assert!(p.first.borrow().is_none());
        assert!(p.thread.borrow().is_empty());
        stage.w().focus_field(p.message.get());
        stage.press(keysym::RETURN);
        stage.pump();
        assert_eq!(sent(stage.w()).len(), 1);
        assert_eq!(&*p.thread.borrow(), "created");
        assert_eq!(p.first.borrow().as_ref().unwrap().1, "Edited draft");
    }

    #[test]
    fn enter_after_saving_a_standalone_agent_waits_for_its_new_dashboard() {
        let host = Rc::new(std::cell::OnceCell::new());
        let mounted = host.clone();
        let status = |ready: bool| {
            Arc::new(Status {
                visible: json!({
                    "intake":{"record":"design"},
                    "fiotes":[{"record":"design","dashboard":{"ready":ready}}]
                }),
                tokens: BTreeMap::new(),
            })
        };
        let mut stage = test_stage(
            [420., 520.],
            Rc::new(move |w, item, root| {
                let p = Panel::new(w, item, "design", "", "");
                p.fresh.replace(Fresh {
                    ready: true,
                    automatic: true,
                    text: "Hello".into(),
                    ..Default::default()
                });
                p.open_account(w);
                w.set(p.accounts, Rc::new(json!([])));
                w.set(p.dashboards, Some(status(false)));
                p.open_page(w, Page::NewThread);
                assert!(w.peek(p.accounts).unwrap().is_null());
                let narrow = w.memo(|_| true);
                show(&p, w, root, narrow);
                assert!(mounted.set(p).is_ok());
            }),
        );
        let p = host.get().unwrap();
        stage.w().set(p.accounts, Rc::new(json!([])));
        stage.pump();
        stage.press(keysym::RETURN);
        stage.pump();
        assert_eq!(stage.w().peek(p.page), Some(Page::NewThread));
        assert_eq!(stage.w().field_text(p.message.get()), Some("Hello"));
        assert_ne!(
            stage.w().peek(p.status).as_deref(),
            Some("Starting the thread…")
        );
        stage.w().set(p.dashboards, Some(status(true)));
        stage.pump();
        assert_eq!(
            stage.w().peek(p.status).as_deref(),
            Some("Starting the thread…")
        );
    }

    #[test]
    fn the_setup_button_survives_status_arriving_while_the_person_clicks() {
        let host = Rc::new(std::cell::OnceCell::new());
        let mounted = host.clone();
        let status = |ready: bool| {
            Arc::new(Status {
                visible: json!({
                    "intake":{"record":"design","title":"Design","enabled":false},
                    "fiotes":[{"record":"design","dashboard":{"enabled":ready,"ready":ready}}]
                }),
                tokens: BTreeMap::new(),
            })
        };
        let mut stage = test_stage(
            [640., 380.],
            Rc::new(move |w, item, root| {
                let p = Panel::new(w, item, "design", "", "");
                p.fresh.borrow_mut().automatic = true;
                p.data.replace(Some(status(false)));
                w.set(p.accounts, Rc::new(json!([])));
                provider_notice(&p, w, root);
                assert!(mounted.set(p).is_ok());
            }),
        );
        let p = host.get().unwrap();
        let button = "Connect a provider for Design";
        assert!(stage.find(Role::Button, button).is_none());
        stage
            .w()
            .set(p.blocked, Some(("design".into(), "Design".into())));
        stage.pump();
        let n = stage.find(Role::Button, button).unwrap();
        let [x, y, width, height] = stage.node_rect(n).unwrap();
        let point = [x + width / 2., y + height / 2.];
        let before = stage.hit(point).unwrap();
        stage.w().set(p.dashboards, Some(status(false)));
        stage.w().notify(p.redraw.id);
        stage.pump();
        let after = stage.hit(point).unwrap();
        assert_eq!((before.1, before.2), (after.1, after.2));
        stage.click(Role::Button, button).unwrap();
        assert_eq!(
            stage.w().peek(p.page),
            Some(Page::Settings(Section::Providers))
        );
        stage.w().set(p.dashboards, Some(status(true)));
        stage.pump();
        assert!(stage.find(Role::Button, button).is_none());
    }

    #[test]
    fn the_last_new_thread_recipient_is_fully_clickable_without_scrolling() {
        let mut stage = test_stage(
            [640., 380.],
            Rc::new(|w, item, root| {
                let p = Panel::new(w, item, "design", "", "");
                p.data.replace(Some(Arc::new(Status {
                    visible: json!({"fiotes":[
                        {"record":"design","title":"Design"},
                        {"record":"review","title":"Review"}
                    ]}),
                    tokens: BTreeMap::new(),
                })));
                let changed = w.signal(());
                let left = participants::split(&p, w, root, Some(changed));
                participants::trigger(&p, w, left, Some(changed));
            }),
        );
        stage.click(Role::Button, "Participants").unwrap();
        let last = stage.find(Role::Button, "Review").unwrap();
        let [x, y, width, height] = stage.node_rect(last).unwrap();
        let hit = stage.hit([x + width / 2., y + height - 1.]).unwrap().1.0;
        assert_eq!(stage.c.w.rows.semantics[&last].checked, Some(false));
        assert_eq!(
            hit,
            last,
            "{x} {y} {width} {height}, hit {:?}, checked {:?}",
            stage.c.w.rows.semantics.get(&hit).map(|s| s.name.clone()),
            stage.c.w.rows.semantics[&last].checked
        );
        assert!(
            stage.click_at([x + width / 2., y + height - 1.]),
            "bounds {x} {y} {width} {height}"
        );
        stage.pump();
        assert!(stage.w().rows.semantics.values().any(|s| {
            s.name
                .as_deref()
                .is_some_and(|name| name == "Reviewer 17" || name == "Review")
                && s.checked == Some(true)
        }));
    }

    #[test]
    fn narrow_recipient_list_reveals_the_last_target_and_returns_to_the_trigger() {
        use lince_content::text::keys::keysym;
        let mut stage = test_stage(
            [230., 420.],
            Rc::new(|w, item, root| {
                let p = Panel::new(w, item, "design", "", "");
                let roster = (0..18)
                    .map(|i| {
                        json!({
                            "record":format!("design-{i}"), "title":format!("Reviewer {i:02}")
                        })
                    })
                    .collect::<Vec<_>>();
                p.data.replace(Some(Arc::new(Status {
                    visible: json!({"fiotes":roster}),
                    tokens: BTreeMap::new(),
                })));
                let changed = w.signal(());
                let left = participants::split(&p, w, root, Some(changed));
                participants::trigger(&p, w, left, Some(changed));
            }),
        );
        stage.click(Role::Button, "Participants").unwrap();
        let last = stage.find(Role::Button, "Reviewer 17").unwrap();
        stage.press(keysym::DOWN);
        stage.pump();
        stage.press(keysym::END);
        stage.pump();
        assert_eq!(stage.w().focus.map(|f| f.1), Some(last));
        let [x, y, width, height] = stage.node_rect(last).unwrap();
        assert!(height > 0. && y + height <= 421.);
        let hit = stage.hit([x + width / 2., y + height - 1.]).unwrap().1.0;
        assert_eq!(stage.c.w.rows.semantics[&last].checked, Some(false));
        assert_eq!(
            hit,
            last,
            "{x} {y} {width} {height}, hit {:?}, checked {:?}",
            stage.c.w.rows.semantics.get(&hit).map(|s| s.name.clone()),
            stage.c.w.rows.semantics[&last].checked
        );
        assert!(
            stage.click_at([x + width / 2., y + height - 1.]),
            "bounds {x} {y} {width} {height}"
        );
        stage.pump();
        assert!(stage.w().rows.semantics.values().any(|s| {
            s.name
                .as_deref()
                .is_some_and(|name| name == "Reviewer 17" || name == "Review")
                && s.checked == Some(true)
        }));
        stage.press(keysym::ESCAPE);
        stage.pump();
        assert!(stage.find(Role::Button, "Reviewer 17").is_none());
        stage.click(Role::Button, "Participants").unwrap();
        stage.click(Role::Button, "Close participants").unwrap();
        assert!(stage.find(Role::Button, "Reviewer 17").is_none());
    }

    #[test]
    fn model_addresses_stay_inside_the_closed_field_after_a_resize() {
        use lince_content::style::Overflow;
        let mut stage = test_stage(
            [388., 300.],
            Rc::new(|w, _, root| {
                settings::parts::picker(
                    w,
                    root,
                    "Model for Design",
                    |_| {
                        model_caption(
                            "Scripted Careful",
                            "Custom endpoint · 127.0.0.1:39341/v1/blue",
                        )
                    },
                    Rc::new(|_| Vec::new()),
                    Rc::new(|_, _| {}),
                );
            }),
        );
        let combo = stage.find(Role::ComboBox, "Model for Design").unwrap();
        let line = stage.w().rows.children(combo).next().unwrap();
        let label = stage.w().rows.children(line).next().unwrap();
        let height = stage.w().rows.lbox[combo as usize].h;
        let layout = stage.w().rows.text[&label].layout.clone().unwrap();
        assert_eq!(layout.lines.len(), 1);
        stage.resize(1, [160., 300.]);
        stage.pump();
        let w = stage.w();
        assert_eq!(w.rows.lbox[combo as usize].h, height);
        assert_eq!(w.layout_of(line).overflow, [Overflow::Clip; 2]);
        assert!(w.rows.lbox[line as usize].h <= layout.height.ceil());
        assert!(w.rows.text[&label].layout.as_ref().unwrap().lines.len() > 1);
        assert_eq!(
            w.rows.semantics[&combo].value.as_deref(),
            Some("Scripted Careful · 127.0.0.1:39341/v1/blue")
        );
    }

    #[test]
    fn selected_models_keep_the_distinguishing_part_of_an_endpoint_in_view() {
        let accounts = json!([{
            "id":"blue",
            "provider_label":"Custom endpoint · 127.0.0.1:1234/v1/blue",
            "models":[{"id":"careful-2","name":"Scripted Careful"}]
        }]);
        let offers = model_offers(&accounts);
        let offer = &offers[0];
        assert_eq!(
            model_caption(&offer.name, &offer.service).as_ref(),
            "Scripted Careful · 127.0.0.1:1234/v1/blue"
        );
        assert_eq!(
            offer.title(),
            "Scripted Careful · Custom endpoint · 127.0.0.1:1234/v1/blue"
        );
        assert_eq!(
            model_caption("Local", "Ollama · localhost").as_ref(),
            "Local · Ollama · localhost"
        );
    }

    #[test]
    fn the_model_picker_keeps_favorites_first_and_searchable_by_id_on_each_account() {
        let accounts = json!([
            {"id":"a","provider_label":"Blue","models":[{"id":"small"},{"id":"large","name":"Careful"}],
             "favorites":["large"]},
            {"id":"b","provider_label":"Green","models":[{"id":"large","name":"Careful"}]},
            {"id":"c","state":"pending","models":[{"id":"waiting"}]}
        ]);
        let choices = model_choices(&model_offers(&accounts), "b", "large");
        assert_eq!(choices.len(), 3);
        assert_eq!(choices[0].name, "Careful · Blue");
        assert_eq!(choices[0].detail, "large");
        assert!(!choices[0].current);
        assert_eq!(choices[1].detail, "small");
        assert_eq!(choices[2].name, "Careful · Green");
        assert!(choices[2].current);
        assert_ne!(choices[0].key, choices[2].key);
    }

    #[test]
    fn saved_accounts_keep_their_identity_in_discovery_and_expired_rows_cannot_be_chosen() {
        let accounts = json!([
            {"id":"one","route":"model","provider":"chatgpt","nickname":"Work","hint":"a…@example.org",
             "models":[{"id":"fresh","name":"Provider name","reasoning":["future"]}], "manual_models":["custom"]},
            {"id":"two","state":"sign-in-again","models":[{"id":"old"}]}
        ]);
        let offers = model_offers(&accounts);
        assert_eq!(offers.len(), 2);
        let listed = offers.iter().find(|o| o.model == "fresh").unwrap();
        assert_eq!(
            listed.title(),
            "Provider name · ChatGPT · Work · a…@example.org"
        );
        assert_eq!(listed.levels, ["future"]);
        assert!(
            offers
                .iter()
                .any(|o| o.model == "custom" && o.title().contains("unverified"))
        );
    }

    #[test]
    fn the_same_model_on_two_accounts_follows_the_speaker_only_after_reset() {
        let accounts = json!([
            {"id":"blue","models":[{"id":"same"}]},
            {"id":"green","models":[{"id":"same"}],"used_by":["design"]}
        ]);
        let roster = json!([{"record":"design",
            "dashboard":{"model":"same","reasoning":"high","fast":true}}]);
        let models = model_offers(&accounts);
        let pinned = json!({"account":"blue","model":"same","chat_only":true});
        let model = ThreadModel::resolve(&accounts, array(&roster), "design", &pinned);
        assert!(model.overridden);
        assert_eq!(model.index(&models), Some(0));
        assert_eq!(model.index(&models[1..]), None);
        assert_eq!(model.placeholder(), "Choose a model");
        assert_eq!(model.reasoning, None);
        assert!(!model.fast);

        let chat = json!({"fiote":"design","chat_only":true});
        let model = ThreadModel::resolve(&accounts, array(&roster), "design", &chat);
        assert!(!model.overridden);
        assert_eq!(model.index(&models), Some(1));
        assert_eq!(model.reasoning.as_deref(), Some("high"));
        assert!(model.fast);
    }

    #[test]
    fn chat_only_applies_to_the_selected_speaker_and_leaves_saved_models_alone() {
        let mut draft = Fresh {
            to: vec!["design".into(), "review".into()],
            chat_only: BTreeSet::from(["design".into(), "removed".into()]),
            ..Fresh::default()
        };
        assert_eq!(
            thread_choices(&draft),
            vec![json!({"fiote":"design","chat_only":true})]
        );
        let model = json!({"fiote":"design","model":"brisk"});
        draft.choices.insert("design".into(), model.clone());
        assert_eq!(
            thread_choices(&draft),
            vec![json!({"fiote":"design","model":"brisk","chat_only":true})]
        );
        assert_eq!(draft.choices["design"], model);
        draft.chat_only.clear();
        assert_eq!(thread_choices(&draft), vec![model]);
    }

    #[test]
    fn first_message_waits_for_the_account_and_the_actual_speaker() {
        use FirstMessage::*;
        let dashboard = json!({
            "intake": {"record":"intake"},
            "fiotes": [
                {"record":"design","slug":"studio","dashboard":{"ready":false}},
                {"record":"intake","dashboard":{"ready":false}},
                {"record":"local","dashboard":{"ready":true}}
            ]
        });
        let mut draft = Fresh {
            automatic: true,
            ..Fresh::default()
        };
        let empty = json!([]);
        let selected = Some(&dashboard);
        let first_message = |f: &Fresh, a: &Value, s: Option<&Value>| {
            super::first_message(f, a, s, &BTreeSet::new())
        };
        assert_eq!(first_message(&draft, &empty, None), Checking);
        assert_eq!(first_message(&draft, &Value::Null, selected), Checking);
        assert_eq!(
            first_message(&draft, &empty, selected),
            Connect("intake".into())
        );
        assert_eq!(
            first_message(&draft, &json!([{"id":"account"}]), selected),
            Connect("intake".into())
        );

        assert_eq!(
            super::first_message(&draft, &empty, selected, &BTreeSet::from(["local".into()])),
            Send
        );
        draft.automatic = false;
        draft.to = vec!["design".into()];
        assert_eq!(
            first_message(&draft, &empty, selected),
            Connect("design".into())
        );
        draft.to.insert(0, "person".into());
        assert_eq!(
            first_message(&draft, &empty, selected),
            Connect("design".into())
        );
        draft.mentioned.insert("design".into());
        assert_eq!(first_message(&draft, &empty, selected), Send);
        let mentions = BTreeSet::from(["studio".into()]);
        assert_eq!(
            super::first_message(&draft, &empty, selected, &mentions),
            Connect("design".into())
        );
        draft.choices.insert(
            "design".into(),
            json!({"fiote":"design","account":"other","model":"atlas"}),
        );
        assert_eq!(
            super::first_message(&draft, &json!([{"id":"other"}]), selected, &mentions),
            Send
        );
        for targets in [
            vec!["local"],
            vec!["person"],
            vec!["person", "design"],
            vec![],
        ] {
            draft.to = targets.into_iter().map(String::from).collect();
            assert_eq!(first_message(&draft, &empty, selected), Send);
        }
    }
}
