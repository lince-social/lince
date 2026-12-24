//! The Source view (SV1–SV86): a canvas item that opens a source — a Lingua publication with the
//! documents it imports, a folder of them, a text file — shows its Records as an outline of
//! documents, lets the user read them and follows their links.
//!
//! Its data is the backend's answer to one run (`runs::InsightRun::OpenSource`), kept apart from
//! the rows with what is open in the outline; the outline is one virtual list over the lines that
//! state gives (`outline::lines`), so only the rows in view exist and a toggle changes its own
//! rows (SV26, SV27). What a reference turns out to be decides what opens: a source is browsed
//! here; a Record of this Cell, a web page, another source or a file are named events the Program
//! hears (`05e` §10), never direct calls. The view only reads (SV6): previews with inputs,
//! importing and the folder actions are the Sync Castle's "Sources" section.

use crate::outline::{self, Line, Preview};
use crate::runs::{InsightRun, SourceAnswer};
use lince_content::bus::MutationId;
use lince_content::list::{ListDef, RowBuilder};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{Live, NIL, NodeIdx, NodeKind, Role, Semantics};
use lince_content::runs::RunState;
use lince_content::style::{Align, LayoutStyle, Sizing, Visual};
use lince_content::view_state::PerItem;
use lince_content::vocab::ItemId;
use lince_content::world::{Builder, World};
use lince_controls::look::{self, BODY, INK, MUTED, SMALL};
use serde_json::Value as J;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// The view's default size (SV1).
pub const SIZE: [f32; 2] = [680.0, 720.0];
/// The longest address (SV2), and the longest one saved (SV81).
pub const MAX_ADDRESS_CHARS: usize = 4_096;
pub const MAX_SAVED_BYTES: usize = 8_192;

pub const CAPTION: &str = "Source file, folder or URI";
pub const HINT: &str = "Open a source or follow a Record reference.";
pub const WORKING: &str = "Working…";
pub const READY: &str = "Ready.";
/// The outline's greatest height (the old view's bounded body).
const BODY_MAX: f32 = 340.0;

/// Emitted to open another source in a view of its own (SV29, SV75): the payload is its address
/// (`Arc<str>`). The Program places a new Source view that opens it.
pub const OPEN_SOURCE: &str = "open-source";
/// The authored Bones and landmarks lesson opens the registered left arm.
/// Only the event crosses into the model. No observation returns to the source.
pub const SHOULDER_BONES: &str = "r_7G6SQ2VAXNX6WZ2Z9RRR883VQA";
pub const OPEN_SHOULDER: &str = "open-shoulder-lesson";
/// Emitted when a reference is a Record of this Cell (SV10, SV34): the payload is its uid
/// (`Arc<str>`). The Program opens the Record's full view.
pub const OPEN_RECORD_UID: &str = "open-record-uid";
/// Emitted when a reference is a web page (SV12): the payload is its address (`Arc<str>`).
pub const OPEN_LINK: &str = "open-link";
/// Emitted when a reference is a media file (SV56–SV58): the payload is the resource as JSON text
/// (`Arc<str>`), for the media components.
pub const OPEN_RESOURCE: &str = "open-resource";

/// A Source view's settings (SV81): the address it shows. `open`: open it when the view is first
/// built (a view made by following a reference); a restored view waits for "Open source" (SV83).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SourceDef {
    pub address: Arc<str>,
    pub open: bool,
}

/// What a Source view keeps apart from its rows.
struct Kept {
    /// The address last opened or restored: what is saved.
    address: Signal<Arc<str>>,
    /// The field's text while its rows are not built, and the field while they are.
    typed: RefCell<Arc<str>>,
    field: Cell<NodeIdx>,
    status: Signal<Arc<str>>,
    /// The backend's answer being browsed.
    data: Signal<Option<Rc<J>>>,
    outline: Signal<Rc<outline::State>>,
    /// The request that is out: an older one's answer is ignored (SV18).
    run: Cell<Option<MutationId>>,
    /// Still to be opened when first built.
    open: Cell<bool>,
}

/// The Source views' kept state, by item.
#[derive(Default)]
pub struct Store {
    kept: PerItem<Kept>,
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("source::Store")
            .field("items", &self.kept.items())
            .finish()
    }
}

impl Store {
    fn kept(&self, w: &mut World, item: ItemId, def: &SourceDef) -> Rc<Kept> {
        self.kept.get_or_make(w, item, |w| Kept {
            address: w.signal(def.address.clone()),
            typed: RefCell::new(def.address.clone()),
            field: Cell::new(NIL),
            status: w.signal(Arc::from(HINT)),
            data: w.signal(None),
            outline: w.signal(Rc::default()),
            run: Cell::new(None),
            open: Cell::new(def.open && !def.address.is_empty()),
        })
    }

    /// The settings to save (SV81); an address over the limit is not saved.
    pub fn settings(&self, w: &World, item: ItemId) -> Option<SourceDef> {
        let k = self.kept.get(w, item)?;
        let address = w.peek(k.address)?;
        Some(SourceDef {
            address: if address.len() <= MAX_SAVED_BYTES && !address.contains('\0') {
                address
            } else {
                Arc::from("")
            },
            open: false,
        })
    }

    pub fn forget(&self, w: &mut World, item: ItemId) {
        self.kept.forget(w, item);
    }
}

fn say(w: &mut World, k: &Kept, text: &str) {
    w.set(k.status, Arc::from(text));
}

/// A refusal's plain reason: without the backend's kind in front.
pub(crate) fn plain(reason: &str) -> &str {
    ["invalid-input: ", "forbidden: ", "conflict: ", "store: "]
        .iter()
        .find_map(|p| reason.strip_prefix(p))
        .unwrap_or(reason)
}

/// Opens `address` in the view (SV7–SV18): a new request replaces an unanswered one.
fn open(w: &mut World, item: ItemId, k: &Rc<Kept>, address: &str) {
    let address = address.trim();
    if address.is_empty() {
        say(w, k, HINT);
        return;
    }
    if w.peek(k.address).as_deref() != Some(address) {
        w.set(k.data, None);
        w.set(k.outline, Rc::default());
        w.set(k.address, Arc::from(address));
    }
    say(w, k, WORKING);
    let id = w.run(
        Some(item),
        None,
        &InsightRun::OpenSource {
            address: address.into(),
        }
        .spec(),
    );
    k.run.set(Some(id));
    let k = k.clone();
    w.on_run_end(id, move |w, state| {
        if k.run.get() != Some(id) {
            return;
        }
        k.run.set(None);
        match state {
            RunState::Done(Some(reply)) => match reply.get::<SourceAnswer>() {
                Some(answer) => answered(w, item, &k, &answer.0),
                None => say(w, &k, "The source could not be read."),
            },
            RunState::Failed(why) => say(w, &k, plain(why)),
            _ => say(w, &k, HINT),
        }
    });
}

/// What the backend answered (SV10–SV15): a source to browse, or something another component shows.
fn answered(w: &mut World, item: ItemId, k: &Rc<Kept>, data: &J) {
    let scope = w
        .items
        .get(&item)
        .and_then(|i| i.scope)
        .unwrap_or_else(|| w.rt.root());
    let emit = |w: &mut World, event: &str, payload: Arc<str>| {
        let name = w.rt.event_name(event);
        w.emit(scope, name, Rc::new(payload));
    };
    if let Some(uid) = data["local_record"].as_str() {
        emit(w, OPEN_RECORD_UID, uid.into());
        say(
            w,
            k,
            "This reference is a Record of this Cell: its view was opened.",
        );
        return;
    }
    if let Some(uri) = data["web"].as_str() {
        emit(w, OPEN_LINK, uri.into());
        say(
            w,
            k,
            "This reference is a web page: it was opened as a link.",
        );
        return;
    }
    if data["resource"].is_object() {
        emit(w, OPEN_RESOURCE, data["resource"].to_string().into());
        say(
            w,
            k,
            "This reference is a media file: it opens in its own component.",
        );
        return;
    }
    if let Some(entry) = data["entry"].as_str() {
        let address: Arc<str> = match data["fragment"].as_str().filter(|f| !f.is_empty()) {
            Some(fragment) if !entry.contains('#') => format!("{entry}#{fragment}").into(),
            _ => entry.into(),
        };
        if address.chars().count() <= MAX_ADDRESS_CHARS {
            *k.typed.borrow_mut() = address.clone();
            if k.field.get() != NIL {
                w.set_field_text(k.field.get(), &address);
            }
            w.set(k.address, address);
        }
    }
    if outline::browsable(data) {
        w.set(k.data, Some(Rc::new(data.clone())));
    }
    say(w, k, READY);
}

fn change(w: &mut World, k: &Kept, f: impl FnOnce(&mut outline::State)) {
    let mut state = w.peek(k.outline).map(|s| (*s).clone()).unwrap_or_default();
    f(&mut state);
    w.set(k.outline, Rc::new(state));
}

/// One line's rows under `row`.
fn line_rows(w: &mut World, row: NodeIdx, item: ItemId, k: &Rc<Kept>, line: Line) {
    let scope = w.current_scope();
    match line {
        Line::Doc {
            key,
            depth,
            title,
            children,
            open,
            preview,
            previewing,
        } => {
            if depth > 0 {
                w.node(
                    row,
                    NodeKind::Box,
                    LayoutStyle::default().w(Sizing::Fixed(f32::from(depth) * 16.0)),
                    Visual::NONE,
                );
            }
            if children {
                let (k1, key1) = (k.clone(), key.clone());
                let name: Arc<str> = format!(
                    "{} children of {title}",
                    if open { "Collapse" } else { "Expand" }
                )
                .into();
                let toggle = look::button(w, row, if open { "▾" } else { "▸" }, move |w| {
                    change(w, &k1, |s| s.toggle(&key1))
                });
                w.semantics(
                    toggle,
                    Semantics {
                        role: Role::Button,
                        name: Some(name.clone()),
                        expanded: Some(open),
                        ..Default::default()
                    },
                );
                look::tip(w, toggle, &name, false);
            }
            let label = w.label(
                row,
                LayoutStyle::default().w(Sizing::Fill(1.0)),
                look::text(BODY, INK),
                &title,
            );
            w.semantics(
                label,
                Semantics {
                    role: Role::ListItem,
                    name: Some(title.clone()),
                    ..Default::default()
                },
            );
            look::tip(w, label, &title, false);
            if preview != Preview::None {
                let (k1, key1) = (k.clone(), key.clone());
                let name: Arc<str> = format!("Preview {title}").into();
                let eye = look::button(w, row, "👁", move |w| match preview {
                    Preview::File => {
                        let open_source = w.rt.event_name(OPEN_SOURCE);
                        w.emit(scope, open_source, Rc::new(Arc::<str>::from(&*key1)));
                    }
                    _ => change(w, &k1, |s| s.preview(&key1)),
                });
                w.semantics(
                    eye,
                    Semantics {
                        role: Role::Button,
                        name: Some(name.clone()),
                        expanded: (preview == Preview::Records).then_some(previewing),
                        ..Default::default()
                    },
                );
                look::tip(w, eye, &name, false);
            }
        }
        Line::Notice => {
            look::paragraph(w, row, SMALL, look::DANGER, outline::REVIEW);
        }
        Line::Title(text) => {
            let n = w.label(
                row,
                LayoutStyle::default().w(Sizing::Fill(1.0)),
                look::text(look::SUBTITLE, INK),
                &text,
            );
            w.semantics(
                n,
                Semantics {
                    role: Role::Label,
                    name: Some(text),
                    ..Default::default()
                },
            );
        }
        Line::Body(text) => {
            look::paragraph(w, row, BODY, INK, &text);
        }
        Line::Tag(text) => {
            look::paragraph(w, row, SMALL, MUTED, &text);
        }
        Line::Link { label, uri } => {
            let (k1, uri1) = (k.clone(), uri.clone());
            let link = look::button(w, row, &label, move |w| open(w, item, &k1, &uri1));
            look::tip(w, link, &uri, false);
        }
        Line::Record { uid } => {
            look::button(w, row, "Open Record", move |w| {
                let open_record = w.rt.event_name(OPEN_RECORD_UID);
                w.emit(scope, open_record, Rc::new(uid.clone()));
            });
        }
        Line::File { uri } => {
            let k1 = k.clone();
            look::button(w, row, "Open file", move |w| open(w, item, &k1, &uri));
        }
        Line::Resource { label, resource } => media_block(w, row, &label, resource),
    }
}

/// A Record's media block (SV35, SV60–SV64): "{title} · {media type}", "Open source" (the
/// reference in its own component, as `open-resource`), and the embedded media card when the media
/// components are installed (`lince_component_hosts::EmbeddedResource`: the player, the picture or the
/// model, with its own controls), else the reference's preview picture.
pub(crate) fn media_block(w: &mut World, row: NodeIdx, label: &str, resource: Arc<str>) {
    let scope = w.current_scope();
    let block = look::column(w, row, 4.0);
    let line = look::row(w, block, 8.0);
    look::label(w, line, BODY, INK, label);
    let json = resource.clone();
    look::button(w, line, "Open source", move |w| {
        let open_resource = w.rt.event_name(OPEN_RESOURCE);
        w.emit(scope, open_resource, Rc::new(json.clone()));
    });
    if let Some(host) = w.ext::<lince_component_hosts::EmbeddedResource>() {
        (host.0)(w, block, &*resource);
    } else {
        crate::preview::resource_preview(w, block, &*resource);
    }
}

/// The Source view's builder.
pub fn source(store: Rc<Store>, def: SourceDef) -> Builder {
    Rc::new(move |w: &mut World, item, root| {
        let k = store.kept(w, item, &def);
        let col = w.node(
            root,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .pad(10.0)
                .gap(8.0)
                .clip(),
            look::castle_visual(),
        );
        look::label(w, col, look::TITLE, INK, "Source");
        let at = look::column(w, col, 0.0);
        look::label(w, at, look::SMALL, INK, CAPTION);
        let typed = k.typed.borrow().clone();
        let field = look::input(
            w,
            at,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            CAPTION,
            &typed,
            MAX_ADDRESS_CHARS,
        );
        let bar = look::row(w, col, 8.0);
        k.field.set(field);
        let k1 = k.clone();
        let go = move |w: &mut World| {
            let address = look::field_text(w, field);
            open(w, item, &k1, &address);
        };
        look::on_submit(w, field, go.clone());
        look::button(w, bar, "Open source", go);
        let k1 = k.clone();
        w.on_cleanup(move |w| {
            if let Some(text) = w.field_text(field) {
                *k1.typed.borrow_mut() = Arc::from(text);
            }
            k1.field.set(NIL);
        });
        let k1 = k.clone();
        let status = w.bound_label(
            col,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            look::text(look::SMALL, INK),
            move |w| w.get(k1.status),
        );
        w.semantics(
            status,
            Semantics {
                role: Role::Label,
                name: Some("Source status".into()),
                live: Some(Live::Polite),
                ..Default::default()
            },
        );
        let lesson = look::column(w, col, 0.);
        let course = k.clone();
        w.effect(move |w| {
            if w.get(course.data).is_some_and(|data| {
                data["browsing"] == true
                    && data["records"].as_array().is_some_and(|records| {
                        records.iter().any(|r| r["source_uid"] == SHOULDER_BONES)
                    })
            }) {
                look::button(w, lesson, "Explore the shoulder in 3D", |w| {
                    let event = w.rt.event_name(OPEN_SHOULDER);
                    w.emit(w.rt.root(), event, Rc::new(()));
                });
            }
        });
        let controls = look::row(w, col, 8.0);
        let (k1, k2) = (k.clone(), k.clone());
        look::keyed(
            w,
            controls,
            move |w| {
                w.get(k1.data)
                    .map(|d| outline::records(&d))
                    .filter(|n| *n > 0)
                    .into_iter()
                    .collect()
            },
            move |w, parent, count: &usize| {
                let row = look::row(w, parent, 8.0);
                look::label(
                    w,
                    row,
                    SMALL,
                    MUTED,
                    &format!("{count} Records · expand to explore, preview to read"),
                );
                let (k3, k4) = (k2.clone(), k2.clone());
                look::toggle(
                    w,
                    row,
                    move |w| {
                        Arc::from(if w.get(k3.outline).all() {
                            "Collapse all"
                        } else {
                            "Expand all"
                        })
                    },
                    move |w| change(w, &k4, |s| s.set_all(!s.all())),
                );
                if w.peek(k2.data)
                    .flatten()
                    .is_some_and(|d| d["browsing"] == true)
                {
                    let k5 = k2.clone();
                    look::button(w, row, "Import through Sync", move |w| {
                        let Some(address) = w.peek(k5.address).filter(|a| !a.is_empty()) else {
                            return;
                        };
                        let scope = w
                            .items
                            .get(&item)
                            .and_then(|i| i.scope)
                            .unwrap_or_else(|| w.rt.root());
                        let name = w.rt.event_name(crate::sources::IMPORT_THROUGH_SYNC);
                        w.emit(scope, name, Rc::new(address));
                    });
                }
                row
            },
        );
        let k1 = k.clone();
        let lines = w.memo(move |w| {
            let state = w.get(k1.outline);
            Rc::new(
                w.get(k1.data)
                    .map(|d| outline::lines(&d, &state))
                    .unwrap_or_default(),
            )
        });
        let k0 = k.clone();
        let build: RowBuilder = Rc::new(move |w: &mut World, list: NodeIdx, index| {
            let k = k0.clone();
            let row = w.owner_node(
                list,
                NodeKind::Box,
                LayoutStyle::row()
                    .w(Sizing::Fill(1.0))
                    .gap(4.0)
                    .pad(2.0)
                    .align(Align::Start, Align::Centre),
                Visual::NONE,
            );
            let line = w.memo(move |w| {
                let i = w.get(index) as usize;
                w.read(lines).get(i).cloned()
            });
            w.effect(move |w| {
                let Some(line) = w.read(line) else { return };
                let k = k.clone();
                w.untrack(|w| line_rows(w, row, item, &k, line));
            });
            row
        });
        let mut ll = LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0));
        ll.max[1] = BODY_MAX;
        let list = w.list(
            col,
            ll,
            Visual::NONE,
            ListDef {
                count: 0,
                row_h: 26.0,
                estimate: Some(&|_| 26.0),
            },
            build,
        );
        w.semantics(
            list,
            Semantics {
                role: Role::List,
                name: Some("Source outline".into()),
                ..Default::default()
            },
        );
        w.effect(move |w| {
            let n = w.read(lines).len() as u32;
            w.set_list_count(list, n);
        });
        if k.open.replace(false) {
            open(w, item, &k, &typed);
        }
    })
}
