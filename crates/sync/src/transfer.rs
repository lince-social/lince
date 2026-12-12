//! The Program prepares renderer-independent transfer forms and validates each
//! transition. Editing a field never changes a Transfer before explicit submit.
//!
//! The old Transfer Castle (`native/transfer_castle.rs` at `51684cbe`): its own frame (padding 14,
//! 10 between parts, clipped, no outer scroll); "COMMITMENTS" over "Transfers" with "+ New
//! transfer", "Use preset…", "Search transfers" and "Refresh"; the controls (Transport, "Trust and
//! contact paths", All and Mine with their counts, each status with its count, "Sort: …", "List"
//! or "● Tree", "Acting Person: …" for a local viewer); the four counts on the canvas colour; the
//! 12 px status; then the commitments board: the list of cards (36 %, scrolling) beside the chosen
//! transfer's detail (64 %, scrolling). An open form takes the board's place, as the old one did.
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
    /// The Cell's review of settling `occurrence` by `quantity`, kept current while the form is
    /// open (the old "transfer_settlement_preview" subscription): its newest row, as data.
    SettlementPreview {
        occurrence: String,
        quantity: f64,
    },
    /// The Cell's review of completing the claims of `occurrences` in `transfer` at once (the old
    /// "transfer_bulk_completion_preview" subscription).
    BulkCompletionPreview {
        transfer: String,
        occurrences: Vec<String>,
    },
}
/// The old Castle's sizes: the caption over the title, the title, the summary's numbers, the
/// small lines, the empty detail's sentence.
const CAPTION: f32 = 10.;
const TITLE: f32 = 22.;
const NUMBER: f32 = 24.;
const SMALL: f32 = 12.;
const DETAIL: f32 = 15.;
/// Transfers a page of the list, as the old.
const PAGE: usize = 30;
/// The old list's and detail's padding, a card's padding, between a card's lines, a tree level's
/// indent, the search field's width.
const WELL_PAD: f32 = 6.;
const CARD_PAD: f32 = 12.;
const CARD_GAP: f32 = 5.;
const INDENT: f32 = 12.;
const SEARCH_W: f32 = 200.;
/// What "Trust and contact paths" does: the Program places a Trust Sand (the old `OpenHere`).
pub struct OpenTrust(pub Rc<dyn Fn(&mut W)>);
/// Asks for a Trust Castle opened for `opening` (the old Trust controls given a subject: a claim,
/// an Organ's permitted Transfer experience, its owner identity); the Program adds it focused.
pub fn open_trust_for(w: &mut W, opening: &lince_trust::Opening) {
    let text: Arc<str> = opening.to_text().into();
    let (name, root) = (w.rt.event_name(lince_trust::OPEN), w.rt.root());
    w.emit(root, name, Rc::new(text));
}

/// The Castle's state, shared by the board, the detail and the form.
#[derive(Clone)]
pub(crate) struct Ctx {
    panel: Rc<Panel>,
    snap: Signal<Value>,
    selected: Signal<String>,
    form: Signal<Value>,
    editors: Signal<Vec<(usize, Node)>>,
    person: Signal<String>,
    /// The detail's sections opened or closed against their default (the old `expanded`).
    expanded: Signal<Vec<String>>,
    /// Whose view the field preview shows (None: no preview; Some(None): the public's).
    viewer: Signal<Option<Option<String>>>,
    result: Signal<Arc<str>>,
    outcome: Signal<Value>,
    /// The Program's forms for the chosen transfer (outcomes, receipt sharing, activation).
    offered: Signal<Vec<Value>>,
    /// Records found for a reference field, by the field's place.
    picks: Signal<(usize, Vec<Value>)>,
    /// The occurrences chosen for one review of their completion claims (the old
    /// `selected_occurrences`).
    bulk: Signal<Vec<String>>,
    /// The review asked of the Cell for the open settlement or bulk completion (Null: none), and
    /// its newest answer (the old `preview_request` and `preview`).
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
    /// The Person acting here: the chosen one for a local viewer, else the viewer (the old
    /// `person_ref`).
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
    /// Opens `f` unless a form is open (the old `ui::open`).
    fn open(&self, w: &mut W, f: Form) {
        if w.peek(self.form).is_some_and(|v| !v.is_null()) {
            return self.say(w, "Save or cancel the open form first");
        }
        w.set(self.viewer, None);
        w.set(self.form, encode(f));
    }
    /// "+ New transfer" or a preset (the old `Command::New`).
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
    /// Asks the Cell for the exact review of `f`, a settlement or a bulk completion, and keeps
    /// `f` as the open form (the old `request_preview`): the earlier review goes.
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
    /// "Review selected completion claims" (the old `bulk`): a form for the chosen occurrences,
    /// its review asked at once.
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
/// Whether `form` waits for the Cell's review before it is confirmed (the old `Footer::Preview`).
pub(crate) fn reviewable(form: &Value) -> bool {
    form["mode"] != "reviewed"
        && matches!(
            form["data"]["action"].as_str(),
            Some("settle-transfer-occurrence" | "complete-transfer-occurrence-claims-bulk")
        )
}
/// A form as the editor keeps it: a wizard's fields made for its step, the review's summary.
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
/// The Castle over `snap`, the Program's transfers; "Refresh" counts `generation` up.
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
        tree: w.signal(false),
        transport: w.signal(initial.transport),
        page: w.signal(0usize),
    };
    let workflow = w.signal(initial.workflow);
    let header = look::wrap_row(w, root);
    let headings = w.node(header, NodeKind::Box, LayoutStyle::column(), Visual::NONE);
    look::label(w, headings, CAPTION, look::INK, "COMMITMENTS");
    look::label(w, headings, TITLE, look::INK, "Transfers");
    let c = ctx.clone();
    button(w, header, "+ New transfer", move |w| c.compose(w, ""));
    let c = ctx.clone();
    dropdown::dropdown(
        w,
        root,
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
    let group = w.node(
        find,
        NodeKind::Box,
        look::column_layout()
            .w(Sizing::Fixed(SEARCH_W))
            .gap(look::COLUMN_GAP),
        Visual::NONE,
    );
    look::label(w, group, SMALL, look::INK, "Search transfers");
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
    controls(&ctx, w, root);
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
            // Forget the run by id before its reply can update a different viewer.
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
        // Save the editor text, including partially typed numbers, without committing
        // fields, rotating the request id, or replacing a focused editor as it changes.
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

/// The old counts: All and Mine over every transfer, each status within Mine when it is chosen.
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

/// The controls: Transport, "Trust and contact paths", All and Mine, each status, "Sort: …",
/// "List" or "● Tree", and for a local viewer "Acting Person: …".
fn controls(ctx: &Ctx, w: &mut W, root: Node) {
    let row = look::wrap_row(w, root);
    let c = ctx.clone();
    w.effect(move |w| {
        let data = w.get(c.snap);
        let (own, f) = (w.get(c.mine), w.get(c.facet));
        let c = c.clone();
        w.untrack(|w| {
            let (total, mine_count, counts) = counts(rows(&data, "transfers"), own);
            let t = c.transport;
            button(w, row, "Transport", move |w| {
                let on = w.peek(t).unwrap_or(false);
                w.set(t, !on);
            });
            button(w, row, "Trust and contact paths", |w| {
                if let Some(open) = w.ext::<OpenTrust>() {
                    (open.0)(w);
                }
            });
            for (key, label, n) in [(false, "All", total), (true, "Mine", mine_count)] {
                let (mine, page) = (c.mine, c.page);
                button(
                    w,
                    row,
                    &format!("{}{label} {n}", if own == key { "● " } else { "" }),
                    move |w| {
                        w.set(mine, key);
                        w.set(page, 0);
                    },
                );
            }
            for ((key, label), n) in model::FILTERS.into_iter().zip(counts) {
                let (facet, page) = (c.facet, c.page);
                button(
                    w,
                    row,
                    &format!("{}{label} {n}", if f == key { "● " } else { "" }),
                    move |w| {
                        w.set(facet, key.to_owned());
                        w.set(page, 0);
                    },
                );
            }
        });
    });
    let sorts = ["attention", "name", "status"];
    let sort = ctx.sort;
    dropdown::dropdown(
        w,
        root,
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
    let mode = look::wrap_row(w, root);
    let tree = ctx.tree;
    look::bound_button(
        w,
        mode,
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
    let acting = look::stack(w, root);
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
                        Some(i) => all[i] = format!("Acting Person: {now}").into(),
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

/// The four counts, each on the canvas colour, 23 % of the row, padding 10: a 12 px caption over
/// a 24 px number.
fn summary(ctx: &Ctx, w: &mut W, root: Node) {
    let row = look::row(w, root, look::COLUMN_GAP);
    let c = ctx.clone();
    w.effect(move |w| {
        let data = w.get(c.snap);
        let own = w.get(c.mine);
        w.untrack(|w| {
            let (_, _, counts) = counts(rows(&data, "transfers"), own);
            for (label, n) in ["Total", "Awaiting me", "Active", "Completed"]
                .into_iter()
                .zip([counts[0], counts[1], counts[3], counts[4]])
            {
                let card = w.node(
                    row,
                    NodeKind::Box,
                    LayoutStyle::column()
                        .w(Sizing::Fill(23.))
                        .pad(look::PANEL_PAD),
                    Visual {
                        fill: lince_controls::theme::token(
                            lince_controls::theme::Token::CanvasBackground,
                        ),
                        ..Visual::NONE
                    },
                );
                look::label(w, card, SMALL, look::INK, label);
                look::label(w, card, NUMBER, look::INK, &n.to_string());
            }
        });
    });
}

/// The commitments board: the list of cards (36 %) beside the detail (64 %), each scrolling with
/// padding 6 and 8 between its parts.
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

/// The list: a card per transfer (its title at 14 px; its status and revision, parties, promises
/// and occurrences at 12 px; "Awaiting your response"), indented by its depth in the tree, thirty a
/// page with "Previous", "page / pages" and "Next".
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
            } else if all.is_empty() {
                "No transfers yet. Create your first commitment."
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
        look::label(w, card, look::BODY, look::INK, &title);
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
            look::label(w, card, SMALL, look::INK, &caption);
        }
        if model::facet(row, "awaiting_me") {
            look::label(w, card, SMALL, look::INK, "Awaiting your response");
        }
        let (selected, uid) = (ctx.selected, model::text(row, "uid"));
        look::make_button(w, card, Some(title.as_str().into()), move |w| {
            w.set(selected, uid.clone())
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

    /// The board shows the old card, the detail its heading, facts and sections, and an action
    /// opens its form in the board's place with the old footer; "Cancel" brings the board back.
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

    /// An occurrence's bulk selection and "Review selected completion claims", and "Review
    /// settlement" with the Cell's review asked by "Refresh review" and used by "Use this review",
    /// as the old.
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
