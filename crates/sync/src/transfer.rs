use super::*;
use lince_controls::dropdown::{self, DropdownDef};
use lince_presentation_models::transfers as model;
use model::Form;
use serde_json::json;
mod detail;
mod form;
mod journeys;
#[derive(Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Kept {
    pub organ: String,
    pub selected: String,
    pub person: String,
    pub search: String,
    pub mine: bool,
    pub facet: String,
    pub sort: String,
    pub tree: bool,
    pub transport: bool,
    pub workflow: Value,
    pub form: Value,
}
#[derive(Clone)]
pub enum Command {
    Audience {
        source: String,
        person: String,
        revision: u64,
        op: Value,
    },
    Karma {
        record: String,
        person: String,
        op: Value,
    },
    Compose {
        person: String,
        preset: String,
    },
    Forms {
        person: String,
        record: String,
        discussion: Option<String>,
    },
    ResultForms {
        person: String,
        result: Value,
    },
    Pick {
        query: String,
        kind: String,
    },
    Edit {
        form: Value,
        op: String,
    },
    ReceiptRead {
        source: String,
        person: String,
    },
    ReceiptSave {
        source: String,
        person: String,
        record: String,
        version: Option<u64>,
        review: Value,
    },
    SettlementPreview {
        occurrence: String,
        quantity: f64,
    },
    BulkCompletionPreview {
        transfer: String,
        occurrences: Vec<String>,
    },
}
const SMALL: f32 = look::SMALL;
const DETAIL: f32 = 15.;
const PAGE: usize = 30;
const WELL_PAD: f32 = 6.;
const CARD_PAD: f32 = 12.;
const CARD_GAP: f32 = 5.;
const INDENT: f32 = 12.;
const SEARCH_W: f32 = 200.;
pub struct OpenTrust(pub Rc<dyn Fn(&mut W)>);
pub fn open_trust_for(w: &mut W, opening: &lince_trust::Opening) {
    let text: Arc<str> = opening.to_text().into();
    let (name, root) = (w.rt.event_name(lince_trust::OPEN), w.rt.root());
    w.emit(root, name, Rc::new(text));
}

#[derive(Clone)]
pub(crate) struct Ctx {
    panel: Rc<Panel>,
    snap: Signal<Value>,
    selected: Signal<String>,
    form: Signal<Value>,
    editors: Signal<Vec<(usize, Node)>>,
    person: Signal<String>,
    expanded: Signal<Vec<String>>,
    viewer: Signal<Option<Option<String>>>,
    result: Signal<Arc<str>>,
    outcome: Signal<Value>,
    offered: Signal<Vec<Value>>,
    picks: Signal<(usize, Vec<Value>)>,
    bulk: Signal<Vec<String>>,
    review: Signal<Value>,
    preview: Signal<Value>,
    query: Signal<String>,
    facet: Signal<String>,
    mine: Signal<bool>,
    sort: Signal<String>,
    tree: Signal<bool>,
    transport: Signal<bool>,
    page: Signal<usize>,
}
impl Ctx {
    fn person(&self, w: &mut W) -> String {
        let data = w.untrack(|w| w.get(self.snap));
        let viewer = &data["context"]["viewer"];
        if viewer["local"] == true {
            w.untrack(|w| w.get(self.person))
        } else {
            model::display(&viewer["person"])
        }
    }
    fn say(&self, w: &mut W, s: &str) {
        w.set(self.panel.status, s.into());
    }
    fn open(&self, w: &mut W, f: Form) {
        if w.peek(self.form).is_some_and(|v| !v.is_null()) {
            return self.say(w, "Save or cancel the open form first");
        }
        w.set(self.viewer, None);
        w.set(self.form, encode(f));
    }
    fn compose(&self, w: &mut W, preset: &str) {
        let ctx = w.untrack(|w| w.get(self.snap))["context"].clone();
        if !model::capability(&ctx, "create") {
            return self.say(
                w,
                "Creation is unavailable. Connect a Person signer to create transfers.",
            );
        }
        let who = self.person(w);
        self.open(w, model::composer(&who, preset));
    }
    fn ask_review(&self, w: &mut W, f: Form) {
        let mut ask = if f.data["action"] == "complete-transfer-occurrence-claims-bulk" {
            json!({"transfer":w.untrack(|w|w.get(self.selected)),"occurrences":w.untrack(|w|w.get(self.bulk))})
        } else {
            let Some(quantity) = f.data["canonical_quantity"]
                .as_f64()
                .filter(|v| *v > 0. && v.is_finite())
            else {
                return self.say(w, "Enter a positive settlement quantity");
            };
            json!({"occurrence":f.data["occurrence"],"quantity":quantity})
        };
        ask["n"] = json!(
            w.peek(self.review)
                .and_then(|v| v["n"].as_u64())
                .unwrap_or(0)
                + 1
        );
        w.set(self.preview, Value::Null);
        w.set(self.form, encode(f));
        w.set(self.review, ask);
    }
    fn bulk_review(&self, w: &mut W) {
        if w.untrack(|w| w.get(self.bulk)).is_empty() {
            return self.say(w, "Select occurrences in this branch first");
        }
        if w.peek(self.form).is_some_and(|v| !v.is_null()) {
            return self.say(w, "Save or cancel the open form first");
        }
        let who = self.person(w);
        w.set(self.viewer, None);
        self.ask_review(w,Form::action("Review selected completion claims",json!({"action":"complete-transfer-occurrence-claims-bulk","person":who,"items":[],"review_token":""})));
    }
}
pub(crate) fn reviewable(form: &Value) -> bool {
    form["mode"] != "reviewed"
        && matches!(
            form["data"]["action"].as_str(),
            Some("settle-transfer-occurrence" | "complete-transfer-occurrence-claims-bulk")
        )
}
pub(crate) fn encode(mut f: Form) -> Value {
    if f.step.is_some() {
        model::fields::composer_fields(&mut f);
    }
    let mut v = serde_json::to_value(&f).unwrap_or_default();
    if f.step == Some(4) {
        v["summary"] = model::review_draft(&f);
    }
    v
}

pub(super) fn mount(p: &Rc<Panel>, w: &mut W, root: Node) {
    let snap = w.signal(Value::Null);
    let generation = w.signal(0u32);
    let panel = p.clone();
    w.effect(move |w| {
        w.get(generation);
        w.untrack(|w| {
            panel.watch(w, Page::Transfers, move |w, v| {
                if !v.is_null() {
                    w.set(snap, v.clone());
                }
            })
        });
    });
    build(p, w, root, snap, generation);
}
fn build(
    p: &Rc<Panel>,
    w: &mut W,
    root: Node,
    snap: Signal<Value>,
    generation: Signal<u32>,
) -> Ctx {
    let initial = w.peek(p.transfer).unwrap_or_default();
    let scope = w.signal((initial.organ, initial.person.clone()));
    let ctx = Ctx {
        panel: p.clone(),
        snap,
        selected: w.signal(initial.selected),
        form: w.signal(initial.form),
        editors: w.signal(Vec::new()),
        person: w.signal(initial.person),
        expanded: w.signal(Vec::new()),
        viewer: w.signal(None),
        result: w.signal(Arc::<str>::from("")),
        outcome: w.signal(Value::Null),
        offered: w.signal(Vec::new()),
        picks: w.signal((usize::MAX, Vec::new())),
        bulk: w.signal(Vec::new()),
        review: w.signal(Value::Null),
        preview: w.signal(Value::Null),
        query: w.signal(initial.search.clone()),
        facet: w.signal(if initial.facet.is_empty() {
            "all".to_owned()
        } else {
            initial.facet
        }),
        mine: w.signal(initial.mine),
        sort: w.signal(if initial.sort.is_empty() {
            "attention".into()
        } else {
            initial.sort
        }),
        tree: w.signal(initial.tree),
        transport: w.signal(initial.transport),
        page: w.signal(0usize),
    };
    let workflow = w.signal(initial.workflow);
    let header = look::wrap_row(w, root);
    let headings = w.node(header, NodeKind::Box, LayoutStyle::column(), Visual::NONE);
    look::label(w, headings, look::STATUS, look::MUTED, "COMMITMENTS");
    look::heading(w, headings, "Transfers");
    acting_person(&ctx, w, header);
    let unavailable = w.signal(true);
    w.effect(move |w| {
        let allowed = w.with(snap, |data| model::capability(&data["context"], "create"));
        w.set(unavailable, !allowed);
    });
    let c = ctx.clone();
    look::action_button(
        w,
        header,
        "+ New transfer",
        unavailable,
        look::ActionStyle::Primary,
        move |w| c.compose(w, ""),
    );
    let preset = look::form_column(w, header, 156.);
    let c = ctx.clone();
    dropdown::dropdown(
        w,
        preset,
        DropdownDef {
            name: "Use preset",
            placeholder: "Use preset…",
        },
        |_| model::PRESETS.iter().map(|s| Arc::from(*s)).collect(),
        |_| None,
        move |w, i| {
            if let Some(preset) = model::PRESETS.get(i) {
                c.compose(w, preset);
            }
        },
    );
    let find = look::wrap_row(w, root);
    filter_caption(w, find, "Search transfers");
    let group = look::form_column(w, find, SEARCH_W);
    let search = look::input(
        w,
        group,
        LayoutStyle::default().w(Sizing::Fill(1.)),
        "Search transfers",
        &initial.search,
        1024,
    );
    let (query, page) = (ctx.query, ctx.page);
    w.effect(move |w| {
        let t = w
            .field_value(search)
            .map(|(t, _)| t.to_string())
            .unwrap_or_default();
        w.untrack(|w| {
            if w.peek(query).as_deref() != Some(t.as_str()) {
                w.set(query, t);
                w.set(page, 0);
            }
        });
    });
    button(w, find, look::tr(look::Tr::Refresh), move |w| {
        let n = w.peek(generation).unwrap_or(0);
        w.set(generation, n.wrapping_add(1));
    });
    let (mine, facet) = (ctx.mine, ctx.facet);
    let filtered = w.memo(move |w| {
        w.get(mine) || w.get(facet) != "all" || w.with(query, |q| !q.is_empty())
    });
    w.effect(move |w| {
        if w.read(filtered) {
            w.untrack(|w| {
                look::named_button(w, find, "Reset filters", "Reset transfer filters", move |w| {
                    w.set_field_text(search, "");
                    w.set(mine, false);
                    w.set(facet, "all".into());
                    w.set(page, 0);
                    w.set_focus(Some(search));
                });
            });
        }
    });
    controls(&ctx, w, root, find);
    summary(&ctx, w, root);
    let status = p.status;
    let line = w.bound_label(
        root,
        LayoutStyle::default().w(Sizing::Fill(1.)),
        look::text(SMALL, look::INK),
        move |w| {
            let s = w.get(status);
            if !s.is_empty() {
                s
            } else if w.with(snap, Value::is_null) {
                "Connecting to the Cell…".into()
            } else if !w.with(snap, |d| model::capability(&d["context"], "create")) {
                "Connect a Person signer to create transfers.".into()
            } else {
                "Connected · live transfers".into()
            }
        },
    );
    w.semantics(
        line,
        Semantics {
            role: Role::Label,
            name: Some("Status".into()),
            live: Some(lince_content::rows::Live::Polite),
            ..Default::default()
        },
    );
    let c = ctx.clone();
    w.effect(move |w| {
        let selected = w.get(c.person);
        let Some((organ, who)) = w.with(snap, |data| {
            let context = data.get("context")?;
            let viewer = &context["viewer"];
            let local = viewer["local"] == true;
            let people = rows(context, "people");
            let who = if local && people.iter().any(|p| p["uid"] == selected) {
                selected.as_str()
            } else {
                context["acting_person"]
                    .as_str()
                    .filter(|_| local)
                    .or_else(|| viewer["person"].as_str())
                    .or_else(|| {
                        people
                            .first()
                            .filter(|_| local)
                            .and_then(|p| p["uid"].as_str())
                    })
                    .unwrap_or_default()
            };
            Some((string(context, "organ").to_owned(), who.to_owned()))
        }) else {
            return;
        };
        let (prior_organ, prior_person) = w.peek(scope).unwrap_or_default();
        if (!prior_organ.is_empty() && prior_organ != organ)
            || (!prior_person.is_empty() && prior_person != who)
        {
            if let Some(id) = c.panel.pending.take() {
                w.forget_run(id);
            }
            w.set(c.panel.status, "Transfer viewer changed".into());
            w.set(c.panel.discussion, None);
            w.set(c.form, Value::Null);
            w.set(c.viewer, None);
            w.set(c.selected, String::new());
            w.set(c.offered, Vec::new());
            w.set(c.bulk, Vec::new());
            w.set(c.review, Value::Null);
            w.set(c.preview, Value::Null);
            w.set(c.picks, (usize::MAX, Vec::new()));
            w.set(c.outcome, Value::Null);
            w.set(c.result, "".into());
            w.set(c.page, 0);
            w.set(workflow, Value::Null);
        }
        if selected != who {
            w.set(c.person, who.clone());
        }
        w.set(scope, (organ, who));
    });
    let (kept, c) = (p.transfer, ctx.clone());
    w.effect(move |w| {
        let mut f = w.get(c.form);
        if f["step"].is_number() {
            for (idx, editor) in w.get(c.editors) {
                if let Some((text, _)) = w.field_value(editor)
                    && let Some(field) = f["fields"].get_mut(idx)
                {
                    field["value"] = Value::String(text.to_string());
                }
            }
        }
        let state = Kept {
            organ: w.get(scope).0,
            selected: w.get(c.selected),
            person: w.get(c.person),
            search: w.get(c.query),
            mine: w.get(c.mine),
            facet: w.get(c.facet),
            sort: w.get(c.sort),
            tree: w.get(c.tree),
            transport: w.get(c.transport),
            workflow: w.get(workflow),
            form: if f["step"].is_number() {
                f
            } else {
                Value::Null
            },
        };
        w.set(kept, state);
    });
    let place = w.node(
        root,
        NodeKind::Box,
        look::column_layout().h(Sizing::Fill(1.)).clip(),
        Visual::NONE,
    );
    let c = ctx.clone();
    let mode = w.memo(move |w| (w.with(c.form, |f| !f.is_null()), w.get(c.transport)));
    let c = ctx.clone();
    w.effect(move |w| {
        let (open, transport) = w.read(mode);
        let c = c.clone();
        w.untrack(|w| {
            if open {
                form::mount(&c, w, place);
            } else if transport {
                let well = w.node(
                    place,
                    NodeKind::Scroll,
                    look::column_layout()
                        .h(Sizing::Fill(1.))
                        .pad(WELL_PAD)
                        .gap(look::COLUMN_GAP)
                        .scroll_y(),
                    Visual::NONE,
                );
                journeys::mount(
                    &c.panel,
                    w,
                    well,
                    c.snap,
                    c.person,
                    c.selected,
                    c.form,
                    c.transport,
                    workflow,
                );
            } else {
                board(&c, w, place);
            }
        });
    });
    let c = ctx.clone();
    w.effect(move |w| {
        let (uid, who) = (w.get(c.selected), w.get(c.person));
        let ready = !w.with(c.snap, Value::is_null);
        let c = c.clone();
        w.untrack(|w| {
            w.set(c.offered, Vec::new());
            if uid.is_empty() || !ready || c.panel.pending.get().is_some() {
                return;
            }
            let (discussion, offered) = (w.get(c.panel.discussion), c.offered);
            c.panel.call(
                w,
                Request::Transfer(Command::Forms {
                    person: who,
                    record: uid,
                    discussion,
                }),
                move |w, v| w.set(offered, v.as_array().cloned().unwrap_or_default()),
            );
        });
    });
    let c = ctx.clone();
    w.effect(move |w| {
        let ask = w.get(c.review);
        if ask.is_null() {
            return;
        }
        let cmd = match ask["occurrence"].as_str() {
            Some(occurrence) => Command::SettlementPreview {
                occurrence: occurrence.to_owned(),
                quantity: ask["quantity"].as_f64().unwrap_or(0.),
            },
            None => Command::BulkCompletionPreview {
                transfer: model::text(&ask, "transfer"),
                occurrences: rows(&ask, "occurrences")
                    .iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect(),
            },
        };
        let (p, preview) = (c.panel.clone(), c.preview);
        w.untrack(|w| {
            p.follow(w, Request::Transfer(cmd), move |w, v| {
                w.set(preview, v.clone())
            });
            c.say(w, "Loading exact review from the Cell…");
        });
    });
    let c = ctx.clone();
    w.effect(move |w| {
        let open = w.with(c.form, reviewable);
        w.untrack(|w| {
            if !open {
                if w.peek(c.review).is_some_and(|v| !v.is_null()) {
                    w.set(c.review, Value::Null);
                }
                if w.peek(c.preview).is_some_and(|v| !v.is_null()) {
                    w.set(c.preview, Value::Null);
                }
            }
        });
    });
    ctx
}

fn counts(all: &[Value], mine: bool) -> (usize, usize, [usize; 7]) {
    let mut counts = [0; 7];
    let mut own = 0;
    for row in all {
        let is_mine = model::facet(row, "mine");
        own += usize::from(is_mine);
        if !mine || is_mine {
            for (count, (key, _)) in counts.iter_mut().zip(model::FILTERS) {
                *count += usize::from(model::facet(row, key));
            }
        }
    }
    (all.len(), own, counts)
}

fn filter_caption(w: &mut W, row: Node, caption: &str) {
    w.label(row, LayoutStyle::default().min_w(98.), look::text(SMALL, look::MUTED), caption);
}

fn controls(ctx: &Ctx, w: &mut W, root: Node, find: Node) {
    let ownership = look::wrap_row(w, root);
    filter_caption(w, ownership, "Participation");
    let row = look::wrap_row(w, root);
    filter_caption(w, row, "Stage");
    let c = ctx.clone();
    w.effect(move |w| {
        let data = w.get(c.snap);
        let (own, f) = (w.get(c.mine), w.get(c.facet));
        let c = c.clone();
        w.untrack(|w| {
            let (total, mine_count, counts) = counts(rows(&data, "transfers"), own);
            for (key, label, n) in [(false, "All", total), (true, "Mine", mine_count)] {
                let (mine, page) = (c.mine, c.page);
                let choice = look::button(
                    w,
                    ownership,
                    &format!("{}{label} {n}", if own == key { "● " } else { "" }),
                    move |w| {
                        w.set(mine, key);
                        w.set(page, 0);
                    },
                );
                let selected = own == key;
                look::bind_button_selection(w, choice, move |_| selected);
            }
            for ((key, label), n) in model::FILTERS.into_iter().zip(counts) {
                let (facet, page) = (c.facet, c.page);
                let choice = look::button(
                    w,
                    row,
                    &format!("{}{label} {n}", if f == key { "● " } else { "" }),
                    move |w| {
                        w.set(facet, key.to_owned());
                        w.set(page, 0);
                    },
                );
                let selected = f == key;
                look::bind_button_selection(w, choice, move |_| selected);
            }
        });
    });
    let sorts = ["attention", "name", "status"];
    let sort = ctx.sort;
    let order = look::form_column(w, find, 144.);
    dropdown::dropdown(
        w,
        order,
        DropdownDef {
            name: "Sort",
            placeholder: "Sort",
        },
        move |w| {
            let now = w.get(sort);
            sorts
                .iter()
                .map(|s| {
                    Arc::from(
                        if *s == now {
                            format!("Sort: {s}")
                        } else {
                            (*s).to_owned()
                        }
                        .as_str(),
                    )
                })
                .collect()
        },
        move |w| {
            let now = w.get(sort);
            sorts.iter().position(|s| *s == now)
        },
        move |w, i| w.set(sort, sorts[i].to_owned()),
    );
    let tree = ctx.tree;
    let view = look::bound_button(
        w,
        find,
        "List or tree",
        move |w| {
            if w.get(tree) {
                "● Tree".into()
            } else {
                "List".into()
            }
        },
        move |w| {
            let on = w.peek(tree).unwrap_or(false);
            w.set(tree, !on);
        },
    );
    look::bind_button_selection(w, view, move |w| w.get(tree));
}

fn acting_person(ctx: &Ctx, w: &mut W, root: Node) {
    let (snap, person, form, status) = (ctx.snap, ctx.person, ctx.form, ctx.panel.status);
    let local = w.memo(move |w| w.with(snap, |d| d["context"]["viewer"]["local"] == true));
    let people = w.memo(move |w| {
        w.with(snap, |d| {
            rows(&d["context"], "people")
                .iter()
                .map(|r| (string(r, "uid").to_owned(), model::title(r)))
                .collect::<Vec<(String, String)>>()
        })
    });
    let acting = look::form_column(w, root, 212.);
    w.effect(move |w| {
        if !w.read(local) {
            return;
        }
        w.untrack(|w| {
            dropdown::dropdown(
                w,
                acting,
                DropdownDef {
                    name: "Acting Person",
                    placeholder: "Acting Person: Choose",
                },
                move |w| {
                    let now = w.get(person);
                    let mut all: Vec<Arc<str>> = w
                        .read(people)
                        .iter()
                        .map(|(_, head)| Arc::from(head.as_str()))
                        .collect();
                    match w.read(people).iter().position(|(uid, _)| *uid == now) {
                        Some(i) => all[i] = format!("Acting Person: {} · {now}", all[i]).into(),
                        None if !now.is_empty() => all.push(format!("Acting Person: {now}").into()),
                        None => {}
                    }
                    all
                },
                move |w| {
                    let now = w.get(person);
                    if now.is_empty() {
                        return None;
                    }
                    let list = w.read(people);
                    Some(
                        list.iter()
                            .position(|(uid, _)| *uid == now)
                            .unwrap_or(list.len()),
                    )
                },
                move |w, i| {
                    if let Some((uid, _)) = w.untrack(|w| w.read(people)).get(i).cloned() {
                        if w.peek(form).is_some_and(|f| !f.is_null()) {
                            w.set(
                                status,
                                "Finish or cancel the open form before changing Person".into(),
                            );
                            return;
                        }
                        w.set(person, uid);
                    }
                },
            );
        });
    });
}

fn summary(ctx: &Ctx, w: &mut W, root: Node) {
    let row = look::wrap_row(w, root);
    let t = ctx.transport;
    let transport = look::button(w, row, "Transport", move |w| {
        let on = w.peek(t).unwrap_or(false);
        w.set(t, !on);
    });
    look::bind_button_selection(w, transport, move |w| w.get(t));
    button(w, row, "Trust and contact paths", |w| {
        if let Some(open) = w.ext::<OpenTrust>() {
            (open.0)(w);
        }
    });

    let c = ctx.clone();
    w.effect(move |w| {
        let data = w.get(c.snap);
        let own = w.get(c.mine);
        w.untrack(|w| {
            let transfers = rows(&data, "transfers");
            if transfers.is_empty() {
                return;
            }
            let (_, _, counts) = counts(transfers, own);
            for (label, n) in ["Total", "Awaiting me", "Active", "Completed"]
                .into_iter()
                .zip([counts[0], counts[1], counts[3], counts[4]])
            {
                let pair = w.node(
                    row,
                    NodeKind::Box,
                    LayoutStyle::row().gap(look::FOCUS_PAD),
                    Visual::NONE,
                );
                look::label(w, pair, SMALL, look::MUTED, label);
                let ink = if label == "Awaiting me" && n > 0 {
                    look::WARNING
                } else {
                    look::INK
                };
                look::label(w, pair, SMALL, ink, &n.to_string());
            }
        });
    });
}

fn board(ctx: &Ctx, w: &mut W, place: Node) {
    let body = w.node(
        place,
        NodeKind::Box,
        LayoutStyle::row()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fill(1.))
            .gap(look::COLUMN_GAP)
            .clip(),
        Visual::NONE,
    );
    let well = |share: f32| {
        look::column_layout()
            .w(Sizing::Fill(share))
            .h(Sizing::Fill(1.))
            .pad(WELL_PAD)
            .gap(look::COLUMN_GAP)
            .scroll_y()
    };
    let list = w.node(body, NodeKind::Scroll, well(36.), Visual::NONE);
    let detail = w.node(body, NodeKind::Scroll, well(64.), Visual::NONE);
    look::split_view(w, body, (list, well(36.)), (detail, well(64.)), 500.);
    let c = ctx.clone();
    w.effect(move |w| {
        let data = w.get(c.snap);
        let (q, f, own, tree, sort, at) = (
            w.get(c.query).trim().to_lowercase(),
            w.get(c.facet),
            w.get(c.mine),
            w.get(c.tree),
            w.get(c.sort),
            w.get(c.page),
        );
        let c = c.clone();
        w.untrack(|w| cards(&c, w, list, &data, &q, &f, own, tree, &sort, at));
    });
    let c = ctx.clone();
    w.effect(move |w| {
        let data = w.get(c.snap);
        let uid = w.get(c.selected);
        w.get(c.person);
        w.get(c.expanded);
        w.get(c.viewer);
        w.get(c.offered);
        w.get(c.bulk);
        let c = c.clone();
        w.untrack(|w| {
            detail::receipts(&c, w, detail);
            match rows(&data, "transfers")
                .iter()
                .find(|r| model::display_ref(&r["uid"]) == uid.as_str())
            {
                Some(row) => detail::render(&c, w, detail, row, &data),
                None if rows(&data, "transfers").is_empty() => {}
                None => {
                    look::paragraph(
                        w,
                        detail,
                        DETAIL,
                        look::INK,
                        "Select a transfer to review its terms, people, progress, and proof.",
                    );
                }
            }
        });
    });
}

#[allow(clippy::too_many_arguments)]
fn cards(
    ctx: &Ctx,
    w: &mut W,
    list: Node,
    data: &Value,
    q: &str,
    f: &str,
    own: bool,
    tree: bool,
    sort: &str,
    at: usize,
) {
    let all = rows(data, "transfers");
    let mut shown = model::filtered_ref(all, own, f, q, sort);
    let hierarchy = tree.then(|| model::Hierarchy::new(all));
    if let Some(h) = &hierarchy {
        shown.sort_by_cached_key(|row| h.path(row));
    }
    if shown.is_empty() {
        look::paragraph(
            w,
            list,
            look::BODY,
            look::INK,
            if data.is_null() {
                "Waiting for transfers…"
            } else if all.is_empty() && model::capability(&data["context"], "create") {
                "No transfers yet. Create your first commitment."
            } else if all.is_empty() {
                "No transfers yet."
            } else {
                "No transfers match this view."
            },
        );
        return;
    }
    let total = shown.len();
    let at = at.min((total - 1) / PAGE);
    for row in shown.into_iter().skip(at * PAGE).take(PAGE) {
        let depth = hierarchy.as_ref().map_or(0, |h| h.depth(row).min(8));
        let holder = if depth > 0 {
            let mut l = look::column_layout();
            l.padding = [INDENT * depth as f32, 0., 0., 0.];
            w.node(list, NodeKind::Box, l, Visual::NONE)
        } else {
            list
        };
        let card = w.node(
            holder,
            NodeKind::Box,
            look::column_layout()
                .pad(CARD_PAD)
                .gap(CARD_GAP)
                .min_h(look::BUTTON_MIN_H),
            look::button_visual(),
        );
        let title = model::title(row);
        look::paragraph(w, card, look::LEAD, look::INK, &title);
        let parties = rows(row, "parties")
            .iter()
            .map(|p| model::display_ref(&p["actor_head"]).into_owned())
            .collect::<Vec<_>>()
            .join(" · ");
        for caption in [
            format!(
                "{} · revision {}",
                model::human(&model::status_ref(row)),
                model::text(row, "revision")
            ),
            parties,
            format!(
                "{} promises · {} occurrences",
                rows(row, "promises").len(),
                rows(row, "occurrences").len()
            ),
        ] {
            look::paragraph(w, card, SMALL, look::MUTED, &caption);
        }
        if model::facet(row, "awaiting_me") {
            look::paragraph(w, card, SMALL, look::WARNING, "Awaiting your response");
        }
        let (selected, uid) = (ctx.selected, model::text(row, "uid"));
        look::make_button(w, card, Some(title.as_str().into()), move |w| {
            w.set(selected, uid.clone())
        });
        let id = model::text(row, "uid");
        w.effect(move |w| {
            let active = w.get(selected) == id;
            look::set_button_selected(w, card, active);
        });
        look::tip(w, card, &title, true);
    }
    if total > PAGE {
        let pages = look::wrap_row(w, list);
        let page = ctx.page;
        if at > 0 {
            button(w, pages, "Previous", move |w| w.set(page, at - 1));
        }
        look::label(
            w,
            pages,
            SMALL,
            look::INK,
            &format!("{} / {}", at + 1, total.div_ceil(PAGE)),
        );
        if (at + 1) * PAGE < total {
            button(w, pages, "Next", move |w| w.set(page, at + 1));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::organ::testing::double;

    fn snapshot() -> Value {
        json!({"context":{"viewer":{"local":true,"person":"r_ana"},"capabilities":{"create":true},"people":[{"uid":"r_ana","head":"Ana"}]},
            "transfers":[{"uid":"r_t1","head":"Garden tools","revision":3,"primary_status":"agreed","inbox_facets":{"awaiting_me":true,"mine":true},
                "parties":[{"uid":"r_p","actor":"r_ana","actor_head":"Ana","level":1,"level_label":"Checked","capabilities":{"commit":true}}],
                "promises":[{"uid":"r_pr","head":"Spade","delta":-1.0,"unit_name":"unit","state":"open","capabilities":{"activate":true}}],
                "occurrences":[]}]})
    }

    #[test]
    fn creation_follows_the_signer_and_reset_restores_the_list_and_keyboard_focus() {
        let data = Rc::new(RefCell::new(None));
        let kept = data.clone();
        let mut d = double(move |w, item, root| {
            let panel = Panel::new(w, item, Page::Transfers);
            let (snap, generation) = (w.signal(Value::Null), w.signal(0_u32));
            build(&panel, w, root, snap, generation);
            *kept.borrow_mut() = Some(snap);
        });
        let snap = data.borrow().unwrap();
        let create = d.find(Role::Button, "+ New transfer").unwrap();
        assert!(d.c.w.rows.semantics[&create].disabled);
        d.w().set(snap, snapshot());
        d.pump();
        assert!(!d.c.w.rows.semantics[&create].disabled);
        let search = d.find(Role::TextInput, "Search transfers").unwrap();
        d.w().set_field_text(search, "unrelated");
        d.pump();
        d.attach();
        assert!(d.find(Role::Button, "Garden tools").is_none());
        d.click(Role::Button, "Reset transfer filters").unwrap();
        d.pump();
        d.attach();
        assert_eq!(d.w().field_text(search), Some(""));
        assert_eq!(d.c.w.focus.map(|(_, node)| node), Some(search));
        assert!(d.find(Role::Button, "Garden tools").is_some());
        assert!(d.find(Role::Button, "Reset transfer filters").is_none());
        let mut revoked = snapshot();
        revoked["context"]["capabilities"]["create"] = json!(false);
        d.w().set(snap, revoked);
        d.pump();
        assert!(d.c.w.rows.semantics[&create].disabled);
    }

    #[test]
    fn large_type_keeps_long_search_text_and_keyboard_access_to_refresh() {
        use lince_content::{harness::Wait, text::keys::keysym, theme::slot};
        let mut d = double(|w, item, root| {
            let panel = Panel::new(w, item, Page::Transfers);
            let (snap, generation) = (w.signal(snapshot()), w.signal(0_u32));
            build(&panel, w, root, snap, generation);
        });
        let mut theme = d.w().theme().clone();
        theme.numbers[slot::FONT_SIZE as usize] = 24.;
        d.w().set_theme(theme);
        d.pump();
        let name = "Search transfers";
        d.click(Role::TextInput, name).unwrap();
        let text =
            "Community garden shared tools for winter storage and the spring planting season";
        d.text(text);
        d.press(keysym::TAB);
        d.wait(Wait::Focused(Role::Button, "Refresh".into()), 5)
            .unwrap();
        let refresh = d.find(Role::Button, "Refresh").unwrap();
        assert!(d.visible(refresh));
        d.press(keysym::RETURN);
        let input = d.find(Role::TextInput, name).unwrap();
        assert_eq!(d.w().field_text(input), Some(text));
    }

    #[test]
    fn typed_draft_survives_reopening_and_scope_change_forgets_the_pending_run() {
        let mut data = snapshot();
        data["context"]["organ"] = json!("r_home");
        data["context"]["viewer"]["person"] = Value::Null;
        data["context"]["acting_person"] = json!("r_ana");
        data["context"]["people"] = json!([]);
        let kept = Rc::new(RefCell::new(None));
        let (k, initial) = (kept.clone(), data.clone());
        let mut d = double(move |w, item, root| {
            let p = Panel::new(w, item, Page::Transfers);
            let (snap, generation) = (w.signal(initial.clone()), w.signal(0u32));
            *k.borrow_mut() = Some(build(&p, w, root, snap, generation));
        });
        let ctx = kept.borrow().clone().unwrap();
        assert_eq!(d.w().get(ctx.person), "r_ana");
        d.click(Role::Button, "+ New transfer").unwrap();
        d.pump();
        let id = d.w().get(ctx.form)["request_id"].clone();
        let title = d.find(Role::TextInput, "Title").unwrap();
        d.w().set_field_text(title, "Seed exchange");
        d.pump();
        assert_eq!(d.find(Role::TextInput, "Title"), Some(title));
        let saved = d.w().get(ctx.panel.transfer);
        assert_eq!(saved.form["request_id"], id);
        assert_eq!(saved.form["data"]["head"], "");
        let saved: Kept = serde_json::from_value(json!(saved)).unwrap();
        drop(d);
        let k = kept.clone();
        let initial = data.clone();
        let mut d = double(move |w, item, root| {
            let p = Panel::new(w, item, Page::Transfers);
            w.set(p.transfer, saved.clone());
            let (snap, generation) = (w.signal(initial.clone()), w.signal(0u32));
            *k.borrow_mut() = Some(build(&p, w, root, snap, generation));
        });
        let ctx = kept.borrow().clone().unwrap();
        let title = d.find(Role::TextInput, "Title").unwrap();
        assert_eq!(d.w().field_text(title), Some("Seed exchange"));
        assert_eq!(d.w().get(ctx.form)["request_id"], id);
        for change in ["person", "organ"] {
            let pending = d.w().run(Some(ctx.panel.item), None, "awaiting response");
            ctx.panel.pending.set(Some(pending));
            if change == "person" {
                data["context"]["acting_person"] = json!("r_beto");
            } else {
                data["context"]["organ"] = json!("r_other");
            }
            d.w().set(ctx.snap, data.clone());
            d.pump();
            assert!(ctx.panel.pending.get().is_none());
            assert!(
                d.w().run_state(pending).is_none(),
                "late replies are dropped by id"
            );
            assert!(d.w().get(ctx.panel.transfer).form.is_null());
        }
    }

    #[test]
    fn journey_paging_resets_on_history_and_recovers_when_rows_disappear() {
        let kept = Rc::new(RefCell::new(None));
        let k = kept.clone();
        let mut d = double(move |w, item, root| {
            let p = Panel::new(w, item, Page::Transfers);
            let (snap, generation) = (w.signal(Value::Null), w.signal(0u32));
            build(&p, w, root, snap, generation);
            *k.borrow_mut() = Some(snap);
        });
        let snap = kept.borrow().expect("built");
        let mut data = snapshot();
        data["context"]["organ"] = json!("r_home");
        data["transfers"] = Value::Array(
            (0..21)
                .map(|i| {
                    json!({
                        "head":format!("Journey {i}"), "uid":format!("r_{i}"),
                        "primary_status":"active", "creator":"r_ana", "promises":[{"transport":{}}]
                    })
                })
                .collect(),
        );
        d.w().set(snap, data.clone());
        d.pump();
        for label in ["Transport", "Journeys"] {
            d.click(Role::Button, label).unwrap();
            d.pump();
        }
        assert!(d.find(Role::Button, "Previous journeys").is_none());
        d.click(Role::Button, "More journeys").unwrap();
        d.pump();
        assert!(d.find(Role::Button, "Journey 20").is_some());
        assert!(d.find(Role::Button, "More journeys").is_none());
        d.click(Role::Button, "Show journey history").unwrap();
        d.pump();
        assert!(d.find(Role::Button, "Journey 0").is_some());
        d.click(Role::Button, "More journeys").unwrap();
        d.pump();
        assert!(d.find(Role::Button, "Previous journeys").is_some());
        data["transfers"].as_array_mut().unwrap().truncate(1);
        d.w().set(snap, data);
        d.pump();
        assert!(d.find(Role::Button, "Journey 0").is_some());
        assert!(d.find(Role::Button, "Previous journeys").is_none());
    }

    #[test]
    fn the_board_shows_cards_detail_and_an_open_form_in_its_place() {
        let kept = Rc::new(RefCell::new(None::<(Signal<Value>, Ctx)>));
        let k = kept.clone();
        let mut d = double(move |w, item, root| {
            w.set_ext(Rc::new(Host(Rc::new(|_, _, _| Err("offline".into())))));
            let p = Panel::new(w, item, Page::Transfers);
            let (snap, generation) = (w.signal(Value::Null), w.signal(0u32));
            let ctx = build(&p, w, root, snap, generation);
            *k.borrow_mut() = Some((snap, ctx));
        });
        let (snap, ctx) = kept.borrow().clone().expect("built");
        d.w().set(snap, snapshot());
        d.pump();
        assert!(d.find(Role::Label, "COMMITMENTS").is_some());
        assert!(d.find(Role::Button, "● All 1").is_some(), "the old counts");
        d.click(Role::Button, "Garden tools").expect("the card");
        d.pump();
        assert!(d.find(Role::Button, "Back").is_some());
        assert!(
            d.find(Role::Button, "− Agreement").is_some(),
            "an open section"
        );
        assert!(d.find(Role::Button, "− Promises (1)").is_some());
        assert!(
            d.find(Role::Button, "Agree").is_some(),
            "the party's agreement"
        );
        d.click(Role::Button, "Activate occurrence")
            .expect("the promise's activation");
        d.pump();
        assert!(!d.w().get(ctx.form).is_null(), "the form opened");
        assert!(
            d.find(Role::Button, "Back").is_none(),
            "the form takes the board's place"
        );
        assert!(
            d.find(Role::Button, "Activate occurrence").is_some(),
            "its footer"
        );
        d.click(Role::Button, "Cancel").expect("Cancel");
        d.pump();
        assert!(d.find(Role::Button, "Back").is_some(), "the board again");
        d.click(Role::Button, "+ New transfer").expect("new");
        d.pump();
        assert!(
            d.find(Role::Button, "● 1. Basics").is_some(),
            "the composer's steps"
        );
        d.click(Role::Button, "Continue").expect("Continue");
        d.pump();
        assert!(
            d.find(Role::Button, "● 2. People").is_some(),
            "the next step"
        );
    }

    #[test]
    fn only_the_authorized_receiver_can_replace_an_occurrence_formula() {
        let kept = Rc::new(RefCell::new(None::<(Signal<Value>, Ctx)>));
        let k = kept.clone();
        let edits = Rc::new(RefCell::new(Vec::new()));
        let submitted = edits.clone();
        let mut d = double(move |w, item, root| {
            let submitted = submitted.clone();
            w.set_ext(Rc::new(Host(Rc::new(move |_, _, request| {
                if let Request::Transfer(Command::Edit { form, op }) = request {
                    assert_eq!(op, "submit");
                    submitted.borrow_mut().push(form);
                }
                Err("offline".into())
            }))));
            let p = Panel::new(w, item, Page::Transfers);
            let (snap, generation) = (w.signal(Value::Null), w.signal(0u32));
            let ctx = build(&p, w, root, snap, generation);
            *k.borrow_mut() = Some((snap, ctx));
        });
        let (snap, ctx) = kept.borrow().clone().unwrap();
        let mut data = snapshot();
        data["transfers"][0]["occurrences"] = json!([{
            "uid":"r_o", "receiver":"r_ana", "quantity":3.0, "revision":5,
            "settlement_preview":{"person":"r_ana"},
            "application":{"formula":"incoming()", "version":2, "source":"default"},
            "capabilities":{"set_application_formula":true}
        }]);
        let transfer = &data["transfers"][0];
        let occurrence = &transfer["occurrences"][0];
        assert!(model::actions::receiver_formula(transfer, occurrence, "r_other").is_none());
        d.w().set(snap, data.clone());
        d.pump();
        d.click(Role::Button, "Garden tools").unwrap();
        d.pump();
        d.click(Role::Button, "Set private formula").unwrap();
        d.pump();
        let input = d.find(Role::TextInput, "Receiver formula").unwrap();
        assert_eq!(d.c.w.field_text(input), Some("incoming()"));
        d.w().set_field_text(input, "bad(");
        d.pump();
        d.click(Role::Button, "Save private formula").unwrap();
        d.pump();
        assert!(edits.borrow().is_empty());
        d.w().set_field_text(input, "incoming() * 2");
        d.pump();
        d.click(Role::Button, "Save private formula").unwrap();
        d.pump();
        let mut form: Form = serde_json::from_value(edits.borrow()[0].clone()).unwrap();
        form.commit_fields().unwrap();
        model::actions::check_receiver_formula(&form, transfer).unwrap();
        assert_eq!(
            form.payload().unwrap(),
            json!({
                "action":"set-transfer-occurrence-application-formula", "occurrence":"r_o",
                "person":"r_ana", "request_id":form.request_id, "formula":"incoming() * 2"
            })
        );
        let mut changed = transfer.clone();
        changed["occurrences"][0]["application"]["version"] = json!(3);
        assert!(model::actions::check_receiver_formula(&form, &changed).is_err());
        data["transfers"][0]["occurrences"][0]["capabilities"]["set_application_formula"] =
            json!(false);
        d.w().set(snap, data);
        d.pump();
        d.click(Role::Button, "Save private formula").unwrap();
        d.pump();
        assert_eq!(edits.borrow().len(), 1);
        assert!(!d.w().get(ctx.form).is_null());
    }

    #[test]
    fn settlement_and_bulk_completion_wait_for_the_cells_review() {
        let kept = Rc::new(RefCell::new(None::<(Signal<Value>, Ctx)>));
        let k = kept.clone();
        let mut d = double(move |w, item, root| {
            w.set_ext(Rc::new(Host(Rc::new(|_, _, _| Err("offline".into())))));
            let p = Panel::new(w, item, Page::Transfers);
            let (snap, generation) = (w.signal(Value::Null), w.signal(0u32));
            let ctx = build(&p, w, root, snap, generation);
            *k.borrow_mut() = Some((snap, ctx));
        });
        let (snap, ctx) = kept.borrow().clone().expect("built");
        let mut data = snapshot();
        data["transfers"][0]["occurrences"] = json!([{"uid":"r_o","path":"1","settlement_progress":{"remaining_quantity":2.0,"settled_quantity":0.0},
            "settlement_preview":{"remaining_quantity":2.0},"capabilities":{"settle":true,"confirm_delivery":true}}]);
        d.w().set(snap, data);
        d.pump();
        d.click(Role::Button, "Garden tools").expect("the card");
        d.pump();
        d.click(Role::Button, "☐ Bulk selection")
            .expect("the old selection");
        d.pump();
        assert!(d.find(Role::Button, "☑ Bulk selection").is_some(), "chosen");
        d.click(Role::Button, "Review selected completion claims")
            .expect("the bulk review");
        d.pump();
        assert_eq!(
            d.w().get(ctx.review),
            json!({"transfer":"r_t1","occurrences":["r_o"],"n":1}),
            "its review asked"
        );
        assert!(
            d.find(Role::Button, "Refresh review").is_some()
                && d.find(Role::Label, "Request a fresh review before confirming.")
                    .is_some()
        );
        d.click(Role::Button, "Cancel").expect("Cancel");
        d.pump();
        assert!(
            d.w().get(ctx.review).is_null(),
            "the review goes with its form"
        );
        d.click(Role::Button, "Review settlement")
            .expect("the settlement");
        d.pump();
        assert!(
            d.w().get(ctx.review).is_null(),
            "asked only by Refresh review"
        );
        d.click(Role::Button, "Refresh review")
            .expect("Refresh review");
        d.pump();
        assert_eq!(
            d.w().get(ctx.review),
            json!({"occurrence":"r_o","quantity":2.0,"n":1})
        );
        let review = json!({"person":"r_ana","occurrence":"r_o","canonical_quantity":2.0,"capabilities":{"settle":true},
            "remaining_quantity":2.0,"expected_remaining_quantity":2.0,"local_delta":1.0,"expected_local_delta":1.0,"application_formula_hash":"h","expected_application_formula_hash":"h",
            "application_formula_version":1,"expected_application_formula_version":1,"remainder_policy":"keep","expected_remainder_policy":"keep"});
        d.w().set(ctx.preview, review);
        d.pump();
        d.click(Role::Button, "Use this review")
            .expect("a matching review");
        d.pump();
        let form = d.w().get(ctx.form);
        assert_eq!(
            (
                form["mode"].as_str(),
                form["title"].as_str(),
                form["data"]["expected_local_delta"].as_f64()
            ),
            (
                Some("reviewed"),
                Some("Confirm reviewed changes"),
                Some(1.0)
            )
        );
        assert!(
            d.find(Role::Button, "Confirm").is_some(),
            "confirmed as its own form"
        );
    }
}
