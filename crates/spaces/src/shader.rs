//! Record-scoped shader authoring. A Castle owns its unsaved documents independently
//! of the live extension and keeps up to eight Record drafts with its placement.
use lince_components::editor::{self, Doc, Syntax};
use lince_content::{
    bus::{RecordId, SubDemand, SubId},
    reactive::{RtExt, Signal},
    rows::{NodeIdx, NodeKind, Role, Semantics},
    style::{LayoutStyle, Sizing, Visual},
    vocab::ItemId,
    world::{Builder, World},
};
use lince_controls::look;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    rc::Rc,
    sync::Arc,
};

mod catalog;
mod organ;
mod preview;
pub use organ::{REMOTE_LOOKUP, REMOTE_PUBLISH, RemoteRecord, Target};
mod readings;
pub mod rules;
pub mod surface;
pub use readings::{READINGS, Readings, current as current_readings};

pub const LOOKUP: &str = "spaces.shader.lookup ";
pub const PUBLISH: &str = "spaces.shader.publish ";
/// Emitted by "Protein": the Program opens the Protein Castle as the editor of the query of this
/// Castle's Area (its first Record is the one edited). Payload: the Castle's `ItemId`.
pub const EDIT_QUERY: &str = "edit-query";
const MAX_CATALOG: usize = 196_608;
const MAX_SOURCE: usize = 65_536;

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Draft {
    #[serde(default)]
    organ: String,
    uid: String,
    catalog: Value,
    effect: String,
    program: String,
    quantity: Option<String>,
    dirty: bool,
    json: Option<String>,
}

impl Draft {
    fn new(organ: String, uid: String, catalog: Value) -> Result<Self, String> {
        let effect = catalog["default_effect"]
            .as_str()
            .ok_or("The extension has no default effect")?
            .to_owned();
        let program = catalog["effects"][&effect]["effect"]["fallback"]
            .as_str()
            .ok_or("The effect has no fallback program")?
            .to_owned();
        Ok(Self {
            organ,
            uid,
            catalog,
            effect,
            program,
            quantity: None,
            dirty: false,
            json: None,
        })
    }
    fn source(&self) -> &str {
        self.catalog["effects"][&self.effect]["effect"]["programs"][&self.program]
            .as_str()
            .unwrap_or("")
    }
    fn revision(&self) -> u64 {
        self.catalog["revision"].as_u64().unwrap_or(0)
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    #[serde(default)]
    organ: String,
    slug: String,
    /// The Area's Protein as JSON text: the Record by its slug, or what the Protein Castle ran.
    #[serde(default)]
    query: String,
    drafts: VecDeque<Draft>,
}

/// The query of the Area that finds the Record (as the old Castle's): one Record by its UID or
/// its slug. An empty slug finds none, and "Protein" still edits it.
fn record_query(slug: &str) -> String {
    let uid = slug.len() == 28
        && slug.starts_with("r_")
        && slug[2..].chars().all(|c| c.is_ascii_alphanumeric());
    let predicate = if uid {
        serde_json::json!({ "uid_eq": slug })
    } else {
        serde_json::json!({ "slug_eq": slug })
    };
    serde_json::json!({ "source": "record", "where": [{ "all": [predicate] }], "order": [], "limit": 1 }).to_string()
}

struct Document {
    doc: Rc<RefCell<Doc>>,
    seen: u64,
}

/// The renderer owns the concrete mesh plan and the view that presents it.
#[derive(Clone)]
pub enum Embedded {
    Stage(lince_content::effect_preview::Adapted),
    Mesh { revision: u64, mount: Builder },
}

pub struct Host {
    pub preset: fn(bool) -> Value,
    pub selected: fn(&Value, &str, &str, &Readings) -> Result<String, String>,
    pub preview: fn(
        &mut World,
        ItemId,
        Target<'_>,
        &Value,
        &str,
        &str,
        &str,
        &Readings,
    ) -> Result<bool, String>,
    pub embedded:
        fn(&Value, &str, &str, &str, [u32; 2], &Readings, bool) -> Result<Embedded, String>,
    pub preferences: fn(&mut World) -> (bool, bool),
    pub release: fn(&mut World, ItemId),
}

pub struct Castle {
    host: Host,
    item: ItemId,
    /// The Area's subscription: its Protein finds the Record.
    area: SubId,
    /// The Area's query was set again ("Open").
    query: Signal<()>,
    /// The Record the Area found, as `#<its id>` (the lookup's token).
    target: Signal<Arc<str>>,
    sub: SubId,
    slug: Signal<Arc<str>>,
    display: Signal<()>,
    status: Signal<Arc<str>>,
    live: RefCell<Option<(Option<RecordId>, String, Value, String)>>,
    saved: RefCell<Saved>,
    document: RefCell<Option<Document>>,
    numeric: RefCell<Option<readings::BindingRun>>,
    quantity: Signal<Arc<str>>,
    previewing: Cell<bool>,
    pending: Cell<bool>,
    stamp: Cell<u64>,
    encoded: RefCell<(u64, Arc<str>)>,
}

impl Castle {
    pub fn new(w: &mut World, item: ItemId, setting: &str, host: Host) -> Rc<Self> {
        let mut saved: Saved = if setting.len() <= 4 * 1024 * 1024 {
            serde_json::from_str(setting).unwrap_or_default()
        } else {
            Saved::default()
        };
        saved.drafts.retain(|d| {
            !d.uid.is_empty()
                && d.uid.len() <= 256
                && d.organ.len() <= 256
                && d.catalog.to_string().len() <= MAX_CATALOG
                && d.catalog["effects"][&d.effect]["effect"]["programs"][&d.program]
                    .as_str()
                    .is_some_and(|s| s.len() <= MAX_SOURCE)
                && d.json.as_ref().is_none_or(|t| t.len() <= MAX_CATALOG)
                && d.quantity.as_ref().is_none_or(|q| q.len() <= 128)
        });
        saved.drafts.truncate(8);
        saved.organ = saved.organ.chars().take(256).collect();
        saved.slug = saved.slug.chars().take(256).collect();
        if saved.query.is_empty()
            || saved.query.len() > MAX_SOURCE
            || serde_json::from_str::<Value>(&saved.query)
                .ok()
                .filter(Value::is_object)
                .is_none()
        {
            saved.query = record_query(&saved.slug);
        }
        Rc::new(Self {
            host,
            item,
            area: w.own_sub(),
            query: w.signal(()),
            target: w.signal(Arc::from("")),
            sub: w.own_sub(),
            slug: w.signal(saved.slug.as_str().into()),
            display: w.signal(()),
            status: w.signal("Enter a Record slug and press Open".into()),
            live: Default::default(),
            saved: RefCell::new(saved),
            document: Default::default(),
            numeric: Default::default(),
            quantity: w.signal(Arc::from("")),
            previewing: Cell::new(false),
            pending: Cell::new(false),
            stamp: Cell::new(1),
            encoded: RefCell::new((0, "".into())),
        })
    }

    fn changed(&self) {
        self.stamp.set(self.stamp.get().wrapping_add(1));
    }

    pub fn snapshot(&self) -> Arc<str> {
        self.capture();
        let stamp = self.stamp.get();
        let mut cache = self.encoded.borrow_mut();
        if cache.0 != stamp {
            if let Ok(text) = serde_json::to_string(&*self.saved.borrow()) {
                *cache = (stamp, text.into());
            }
        }
        cache.1.clone()
    }

    fn capture(&self) {
        let mut view = self.document.borrow_mut();
        let Some(open) = view.as_mut() else { return };
        let doc = open.doc.borrow();
        if doc.revision == open.seen {
            return;
        }
        let mut saved = self.saved.borrow_mut();
        let Some(d) = saved.drafts.back_mut() else {
            return;
        };
        let text = doc.text();
        if d.json.is_some() {
            d.json = Some(text);
        } else {
            d.catalog["effects"][&d.effect]["effect"]["programs"][&d.program] = Value::String(text);
        }
        open.seen = doc.revision;
        d.dirty = true;
        self.changed();
    }

    fn reopen(&self, w: &mut World) {
        let saved = self.saved.borrow();
        let doc = saved.drafts.back().map(|d| {
            let (text, syntax) = match &d.json {
                Some(json) => (json.as_str(), Syntax::C),
                None => (d.source(), Syntax::Rust),
            };
            Document {
                doc: Doc::new(text, syntax, 4),
                seen: 0,
            }
        });
        self.document.replace(doc);
        self.changed();
        w.notify(self.display.id);
    }

    fn set_slug(&self, w: &mut World, organ: &str, slug: &str) {
        let slug = slug.trim().trim_start_matches(['@', '#']);
        if self.pending.get() {
            return;
        }
        let organ = organ.trim();
        if organ.len() > 256 || slug.chars().count() > 256 {
            w.set(
                self.status,
                "Use a Record slug or UID and an Organ UID of up to 256 characters".into(),
            );
            return;
        }
        self.capture();
        self.previewing.set(false);
        (self.host.release)(w, self.item);
        self.live.take();
        self.document.take();
        {
            let mut saved = self.saved.borrow_mut();
            saved.slug = slug.into();
            saved.organ = organ.to_owned();
            saved.query = record_query(slug);
        }
        self.changed();
        w.set(self.target, Arc::from(""));
        w.set_always(self.query, ());
        w.set_always(self.slug, slug.into());
        w.set(
            self.status,
            if slug.is_empty() {
                "Enter a Record slug and press Open"
            } else {
                "Finding the Record…"
            }
            .into(),
        );
        w.notify(self.display.id);
    }

    fn receive(
        &self,
        w: &mut World,
        id: Option<RecordId>,
        uid: String,
        raw: &str,
        quantity: String,
    ) {
        let catalog = if raw.is_empty() {
            (self.host.preset)(false)
        } else {
            match serde_json::from_str(raw) {
                Ok(c) => c,
                Err(e) => {
                    self.unavailable(w, e.to_string().into());
                    return;
                }
            }
        };
        self.capture();
        let same = self
            .live
            .borrow()
            .as_ref()
            .is_some_and(|(r, previous, _, _)| *r == id && previous == &uid);
        if !same {
            self.previewing.set(false);
            (self.host.release)(w, self.item);
        }
        let quantity_changed = w.peek(self.quantity).as_deref() != Some(quantity.as_str());
        w.set(self.quantity, quantity.as_str().into());
        self.live
            .replace(Some((id, uid.clone(), catalog.clone(), quantity)));
        let mut saved = self.saved.borrow_mut();
        let organ = saved.organ.clone();
        if same
            && let Some(d) = saved.drafts.back()
            && d.uid == uid
            && d.organ == organ
            && (d.dirty || d.revision() == catalog["revision"].as_u64().unwrap_or(0))
        {
            if d.dirty && Some(d.revision()) != catalog["revision"].as_u64() {
                w.set(
                    self.status,
                    "The saved extension changed. Your draft is kept.".into(),
                );
            }
            if quantity_changed {
                w.notify(self.display.id);
            }
            return;
        }
        let old = saved
            .drafts
            .iter()
            .position(|d| d.uid == uid && d.organ == organ)
            .and_then(|i| saved.drafts.remove(i));
        let draft = if let Some(d) =
            old.filter(|d| d.dirty || d.revision() == catalog["revision"].as_u64().unwrap_or(0))
        {
            d
        } else {
            match Draft::new(organ, uid, catalog) {
                Ok(d) => d,
                Err(e) => {
                    drop(saved);
                    self.unavailable(w, e.into());
                    return;
                }
            }
        };
        if saved.drafts.len() >= 8 {
            saved.drafts.pop_front();
        }
        saved.drafts.push_back(draft);
        drop(saved);
        self.reopen(w);
        w.set(self.status, "Record loaded".into());
    }

    pub fn builder(self: &Rc<Self>) -> Builder {
        let this = self.clone();
        Rc::new(move |w, item, root| {
            let release = this.host.release;
            let c = this.clone();
            w.on_cleanup(move |w| {
                c.previewing.set(false);
                release(w, item);
            });
            let page = w.node(
                root,
                NodeKind::Box,
                look::column_layout()
                    .h(Sizing::Fill(1.0))
                    .gap(look::CASTLE_GAP)
                    .pad(look::CASTLE_PAD)
                    .clip(),
                look::castle_visual(),
            );
            let row = w.node(
                page,
                NodeKind::Box,
                LayoutStyle::wrap()
                    .w(Sizing::Fill(1.0))
                    .gaps(look::CASTLE_GAP, look::CASTLE_GAP)
                    .align(
                        lince_content::style::Align::Start,
                        lince_content::style::Align::Centre,
                    ),
                Visual::NONE,
            );
            look::label(w, row, look::SECTION, look::INK, "Shader Castle");
            let (from, edit_query) = (w.current_scope(), w.rt.event_name(EDIT_QUERY));
            crate::parts::castle_button(w, row, "Protein", move |w| {
                w.emit(from, edit_query, Rc::new(item))
            });
            look::label(w, row, look::BODY, look::INK, "Record slug");
            let editor = Visual {
                fill: 0,
                border: look::EDGE,
                border_colour: look::ACCENT,
                radius: 0.0,
                shadow: None,
            };
            let slug = look::input(
                w,
                row,
                LayoutStyle::default().w(Sizing::Fixed(220.0)).pad(6.0),
                "Record slug",
                &this.saved.borrow().slug,
                256,
            );
            w.set_visual(slug, editor);
            let organ_cell = Rc::new(Cell::new(None::<NodeIdx>));
            let (c, organ_field) = (this.clone(), organ_cell.clone());
            crate::parts::castle_button(w, row, "Open", move |w| {
                let text = w.field_text(slug).unwrap_or("").to_owned();
                let organ = organ_field
                    .get()
                    .and_then(|f| w.field_text(f))
                    .unwrap_or("")
                    .to_owned();
                c.set_slug(w, &organ, &text);
            });
            let c = this.clone();
            crate::parts::castle_button(w, row, "Create extension / Energy example", move |w| {
                c.publish(w, true)
            });
            let status = this.status;
            let n = w.bound_label(
                page,
                LayoutStyle::default().w(Sizing::Fill(1.0)),
                look::text(look::STATUS, look::INK),
                move |w| w.get(status),
            );
            w.semantics(
                n,
                Semantics {
                    role: Role::Label,
                    name: Some("Shader status".into()),
                    live: Some(lince_content::rows::Live::Polite),
                    ..Default::default()
                },
            );
            let place = w.node(
                page,
                NodeKind::Box,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0))
                    .clip(),
                Visual {
                    fill: look::token(lince_controls::theme::Token::CanvasBackground),
                    ..Visual::NONE
                },
            );
            w.semantics(
                place,
                Semantics {
                    role: Role::Group,
                    name: Some("Shader canvas".into()),
                    ..Default::default()
                },
            );
            let source = w.node(
                page,
                NodeKind::Box,
                LayoutStyle::wrap()
                    .w(Sizing::Fill(1.0))
                    .gaps(look::CASTLE_GAP, look::CASTLE_GAP)
                    .align(
                        lince_content::style::Align::Start,
                        lince_content::style::Align::Centre,
                    ),
                Visual::NONE,
            );
            look::label(
                w,
                source,
                look::STATUS,
                look::INK,
                "Source Organ UID (blank for this Cell)",
            );
            let organ = look::input(
                w,
                source,
                LayoutStyle::default().w(Sizing::Fixed(220.0)).pad(6.0),
                "Source Organ UID (blank for this Cell)",
                &this.saved.borrow().organ,
                256,
            );
            w.set_visual(organ, editor);
            organ_cell.set(Some(organ));
            look::paragraph(
                w,
                page,
                look::STATUS,
                look::INK,
                "Edit the Record's WGSL extension below. Save / Apply publishes a validated effect. The Record description is unchanged; drafts are kept separately for up to eight selected Records.",
            );
            let c = this.clone();
            w.effect(move |w| {
                let slug = w.get(c.slug);
                let organ = c.saved.borrow().organ.clone();
                if !slug.is_empty() && !organ.is_empty() {
                    c.remote_lookup(w, &organ, &slug);
                }
            });
            let c = this.clone();
            w.effect(move |w| {
                w.get(c.query);
                let (query, organ) = {
                    let s = c.saved.borrow();
                    (s.query.clone(), s.organ.clone())
                };
                if query.is_empty() || !organ.is_empty() {
                    return;
                }
                let fields = ["head"].iter().filter_map(|k| w.schema.id(k)).collect();
                w.open_query(
                    item,
                    c.area,
                    query.into(),
                    SubDemand {
                        live: true,
                        window: 0..1,
                        fields,
                        keys_only: false,
                    },
                );
                let area = c.area;
                w.on_cleanup(move |w| w.unsubscribe(area));
            });
            let c = this.clone();
            w.effect(move |w| {
                w.get(c.query);
                if !c.saved.borrow().organ.is_empty() {
                    return;
                }
                let keys = w.sub_keys(c.area);
                if let Some(id) = keys.first().and_then(|key| w.sub_record(c.area, *key)) {
                    w.set(c.target, Arc::from(format!("#{id}")));
                } else if let Some(sub) = w.store.subs.get(&c.area)
                    && (sub.rev > 0 || sub.closed.is_some())
                {
                    let blank = *sub.query == *record_query("");
                    let closed = sub.closed.is_some();
                    let why = sub
                        .closed
                        .clone()
                        .unwrap_or_else(|| "No Record with that slug".into());
                    w.set(c.target, Arc::from(""));
                    if closed || !blank {
                        w.untrack(|w| c.unavailable(w, why));
                    }
                }
                let ran = w.store.subs.get(&c.area).map(|s| s.query.clone());
                if let Some(ran) = ran {
                    let mut saved = c.saved.borrow_mut();
                    if !ran.is_empty() && *saved.query != *ran && ran.len() <= MAX_SOURCE {
                        saved.query = ran.to_string();
                        drop(saved);
                        c.changed();
                    }
                }
            });
            let c = this.clone();
            w.effect(move |w| {
                let uid = w.get(c.target);
                if uid.is_empty() || !c.saved.borrow().organ.is_empty() {
                    return;
                }
                let keys = ["head", "quantity", "extension", "shader_uid"];
                let fields = keys.iter().filter_map(|k| w.schema.id(k)).collect();
                w.open_query(
                    item,
                    c.sub,
                    format!("{LOOKUP}{uid}").into(),
                    SubDemand {
                        live: true,
                        window: 0..1,
                        fields,
                        keys_only: false,
                    },
                );
                let sub = c.sub;
                w.on_cleanup(move |w| w.unsubscribe(sub));
            });
            let c = this.clone();
            w.effect(move |w| {
                if w.get(c.target).is_empty() || !c.saved.borrow().organ.is_empty() {
                    return;
                }
                let keys = w.sub_keys(c.sub);
                if let Some(id) = keys.first().and_then(|key| w.sub_record(c.sub, *key)) {
                    let mut field = |name| {
                        w.schema
                            .id(name)
                            .map(|f| w.cell(id, f).display())
                            .unwrap_or_default()
                    };
                    let (uid, ext, qty) =
                        (field("shader_uid"), field("extension"), field("quantity"));
                    if !uid.is_empty() {
                        w.untrack(|w| {
                            c.receive(w, Some(id), uid.to_string(), &ext, qty.replace('−', "-"))
                        });
                    }
                } else if let Some(sub) = w.store.subs.get(&c.sub)
                    && (sub.rev > 0 || sub.closed.is_some())
                {
                    let why = sub
                        .closed
                        .clone()
                        .unwrap_or_else(|| "No Record with that slug".into());
                    w.untrack(|w| c.unavailable(w, why));
                }
            });
            let c = this.clone();
            w.effect(move |w| {
                w.get(c.display);
                w.untrack(|w| {
                    c.draw(w, place);
                    if c.previewing.get() {
                        c.preview(w);
                    }
                });
            });
        })
    }

    fn edit(&self, w: &mut World, f: impl FnOnce(&mut Draft) -> Result<(), String>) {
        if self.pending.get() || self.live.borrow().is_none() {
            return;
        }
        self.capture();
        let result = self.saved.borrow_mut().drafts.back_mut().map(f);
        match result {
            Some(Ok(())) => self.reopen(w),
            Some(Err(e)) => {
                w.set(self.status, e.into());
            }
            None => {}
        }
    }

    fn preview(&self, w: &mut World) {
        self.capture();
        let result = (|| {
            let live = self.live.borrow();
            let (id, uid, _, qty) = live.as_ref().ok_or("Choose a Record first")?;
            let saved = self.saved.borrow();
            let draft = saved
                .drafts
                .back()
                .filter(|d| d.uid == *uid && d.organ == saved.organ)
                .ok_or("This draft belongs to a different Record.")?;
            if draft.json.is_some() {
                return Err("Apply the catalog changes to preview the edited program.".into());
            }
            let readings = self.draft_readings(w, draft);
            let program = (self.host.selected)(
                &draft.catalog,
                &draft.effect,
                draft.quantity.as_deref().unwrap_or(qty),
                &readings,
            )?;
            let source = draft.catalog["effects"][&draft.effect]["effect"]["programs"][&program]
                .as_str()
                .ok_or("The selected program is missing")?;
            let shown = (self.host.preview)(
                w,
                self.item,
                match id {
                    Some(id) => Target::Local(*id),
                    None => Target::Organ(&draft.organ, &draft.uid),
                },
                &draft.catalog,
                &draft.effect,
                source,
                draft.quantity.as_deref().unwrap_or(qty),
                &readings,
            )?;
            self.previewing.set(true);
            let where_shown = if shown {
                "on the Record"
            } else {
                "when the Record is shown"
            };
            Ok::<String, String>(format!("Preview program · {program} · {where_shown}"))
        })();
        if result.is_err() {
            (self.host.release)(w, self.item);
        }
        w.set(self.status, result.unwrap_or_else(|e| e).into());
    }

    fn publish(self: &Rc<Self>, w: &mut World, example: bool) {
        if self.pending.get() || example && !w.operation_allowed("add a shader example") {
            return;
        }
        self.capture();
        let Some((id, uid, _, _)) = self.live.borrow().as_ref().cloned() else {
            w.set(self.status, "Choose a Record first".into());
            return;
        };
        let published = {
            let saved = self.saved.borrow();
            let Some(d) = saved.drafts.back() else { return };
            if example && d.revision() != 0 {
                w.set(
                    self.status,
                    "This Record already has a shader extension".into(),
                );
                return;
            }
            let mut catalog = if example {
                (self.host.preset)(true)
            } else if let Some(raw) = &d.json {
                match serde_json::from_str(raw) {
                    Ok(c) => c,
                    Err(e) => {
                        w.set(self.status, e.to_string().into());
                        return;
                    }
                }
            } else {
                d.catalog.clone()
            };
            let Some(next) = d.revision().checked_add(1) else {
                w.set(
                    self.status,
                    "The extension revision cannot go higher".into(),
                );
                return;
            };
            if !catalog.is_object() {
                w.set(self.status, "The effect catalog must be an object".into());
                return;
            }
            catalog["revision"] = next.into();
            catalog
        };
        let body = published.to_string();
        if body.len() > MAX_CATALOG {
            w.set(self.status, "The effect catalog exceeds 192 KiB".into());
            return;
        }
        let submitted = self.stamp.get();
        let organ = self.saved.borrow().organ.clone();
        let submitted_uid = (organ.clone(), uid.clone());
        self.pending.set(true);
        let spec = if organ.is_empty() {
            format!("{PUBLISH}{body}")
        } else {
            format!(
                "{REMOTE_PUBLISH}{}",
                serde_json::json!([organ, uid, published])
            )
        };
        let id = w.run(Some(self.item), id, &spec);
        let c = self.clone();
        w.set(self.status, "Validating and saving the extension…".into());
        w.on_run_end(id, move |w, state| {
            c.pending.set(false);
            w.forget_run(id);
            if !w.rt.signal_alive(c.status.id) {
                return;
            }
            if state.reply().and_then(|r| r.get::<u64>()).is_some() {
                c.capture();
                let edited = submitted != c.stamp.get();
                if let Some(d) = c
                    .saved
                    .borrow_mut()
                    .drafts
                    .iter_mut()
                    .find(|d| d.organ == submitted_uid.0 && d.uid == submitted_uid.1)
                {
                    if edited {
                        d.catalog["revision"] = published["revision"].clone();
                    } else if let Ok(mut new) =
                        Draft::new(d.organ.clone(), d.uid.clone(), published)
                    {
                        new.quantity = d.quantity.clone();
                        *d = new;
                    }
                }
                if edited {
                    c.changed();
                } else {
                    c.reopen(w);
                }
                c.previewing.set(false);
                (c.host.release)(w, c.item);
                w.set(
                    c.status,
                    if edited {
                        "Shader saved. Later edits are still a draft."
                    } else {
                        "Shader extension saved"
                    }
                    .into(),
                );
                if example {
                    w.report_operation(c.item, "add a shader example");
                }
            } else if let lince_content::runs::RunState::Failed(e) = state {
                w.set(c.status, e.clone());
            } else {
                w.set(c.status, "Shader publication stopped".into());
            }
        });
    }

    fn draw(self: &Rc<Self>, w: &mut World, page: NodeIdx) {
        let live = self.live.borrow();
        let Some((_, _, _, qty)) = live.as_ref() else {
            return;
        };
        let saved = self.saved.borrow();
        let Some(d) = saved.drafts.back() else { return };
        let panel = w.node(
            page,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .clip(),
            Visual {
                fill: look::SURFACE,
                ..Visual::NONE
            },
        );
        let page = w.node(
            panel,
            NodeKind::Scroll,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .scroll_y()
                .gap(look::CASTLE_GAP)
                .pad(12.0),
            Visual::NONE,
        );
        look::heading(w, page, "Record WGSL extension");
        let commands = look::stack(w, page);
        let c = self.clone();
        look::button(w, commands, "Save / Apply", move |w| c.publish(w, false));
        let c = self.clone();
        look::button(w, commands, "Reload working", move |w| {
            let latest = c
                .live
                .borrow()
                .as_ref()
                .map(|(_, uid, catalog, _)| (uid.clone(), catalog.clone()));
            if let Some((uid, catalog)) = latest {
                c.edit(w, |d| {
                    *d = Draft::new(d.organ.clone(), uid, catalog)?;
                    Ok(())
                });
            }
        });
        let c = self.clone();
        look::button(w, commands, "Follow Record quantity", move |w| {
            c.edit(w, |d| {
                d.quantity = None;
                Ok(())
            });
            c.preview(w);
        });
        look::label(
            w,
            page,
            look::BODY,
            look::INK,
            &format!("{} · revision {}", d.uid, d.revision()),
        );
        let c = self.clone();
        if d.json.is_some() {
            crate::parts::castle_button(w, page, "Use catalog changes", move |w| {
                c.edit(w, |d| {
                    let mut catalog: Value = serde_json::from_str(d.json.as_deref().unwrap_or(""))
                        .map_err(|e| e.to_string())?;
                    if !catalog.is_object() {
                        return Err("The effect catalog must be an object".into());
                    }
                    catalog["revision"] = d.revision().into();
                    let mut next = Draft::new(d.organ.clone(), d.uid.clone(), catalog)?;
                    next.dirty = true;
                    next.quantity = d.quantity.clone();
                    *d = next;
                    Ok(())
                })
            });
        } else {
            self.catalog_controls(w, page, d);
            self.binding_controls(w, page, d);
            self.rule_controls(w, page, d, qty);
            crate::parts::castle_button(
                w,
                page,
                "Edit effect catalog, rules and inputs",
                move |w| {
                    c.edit(w, |d| {
                        d.json = Some(
                            serde_json::to_string_pretty(&d.catalog).map_err(|e| e.to_string())?,
                        );
                        Ok(())
                    })
                },
            );
            if let Some(effects) = d.catalog["effects"].as_object() {
                let row = crate::parts::row(w, page);
                for (id, effect) in effects {
                    let (c, id) = (self.clone(), id.clone());
                    crate::parts::castle_button(w, row, effect["label"].as_str().unwrap_or(&id), {
                        let id = id.clone();
                        move |w| {
                            c.edit(w, |d| {
                                d.effect = id.clone();
                                d.program = d.catalog["effects"][&id]["effect"]["fallback"]
                                    .as_str()
                                    .ok_or("Missing fallback program")?
                                    .to_owned();
                                Ok(())
                            })
                        }
                    });
                }
            }
            if let Some(programs) =
                d.catalog["effects"][&d.effect]["effect"]["programs"].as_object()
            {
                let row = crate::parts::row(w, page);
                for key in programs.keys() {
                    let (c, name) = (self.clone(), key.clone());
                    crate::parts::castle_button(
                        w,
                        row,
                        &format!("Edit program: {key}"),
                        move |w| {
                            c.edit(w, |d| {
                                d.program = name.clone();
                                Ok(())
                            })
                        },
                    );
                }
            }
            let row = crate::parts::row(w, page);
            let quantity = look::input(
                w,
                row,
                LayoutStyle::default().w(Sizing::Fill(1.0)),
                "Preview quantity",
                d.quantity.as_deref().unwrap_or(qty),
                128,
            );
            let c = self.clone();
            crate::parts::castle_button(w, row, "Preview quantity", move |w| {
                let text = w.field_text(quantity).unwrap_or("").trim().to_owned();
                c.edit(w, |d| {
                    d.quantity = Some(text);
                    Ok(())
                });
                c.preview(w);
            });
        }
        if d.json.is_none() {
            self.preview_pane(w, page);
        }
        let c = self.clone();
        crate::parts::castle_button(w, page, "Preview selected program", move |w| c.preview(w));
        if let Some(doc) = self.document.borrow().as_ref().map(|open| open.doc.clone()) {
            let body = w.node(
                page,
                NodeKind::Box,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fixed(420.0)),
                Visual::NONE,
            );
            editor::editor(doc, w.mono_face, 14.0)(w, self.item, body);
        }
    }
}
