//! What a rendered body holds beyond its text (DE30–DE71): links that open, Records embedded in
//! place, pictures by their kind of source, and the "Transclude…" panel. Content cuts the body
//! into blocks and builds their text (`content::markdown`); this module is the host of its two
//! hooks, installed once ([`install`]): [`markdown::OpenLink`] — a link was opened — and
//! [`markdown::BlockHook`] — a transclusion, a picture or a diagram to build.
//!
//! - **Links** (DE30–DE38, DE33 changed: one Tab stop per link, under the block's text): a
//!   target is cleaned (spaces, a leading "record:", a leading "@"); an address opens a Source
//!   view ([`OPEN_SOURCE`], lince-insight's); anything else is a Record's identity or slug, found
//!   by one query of the item and opened as its full view (`view::OPEN_RECORD`).
//! - **Transclusion** (DE57–DE68): `![[target]]` shows the Record's title as a button that opens
//!   it, then its body, read-only, by every rule of this module; live (one query for the
//!   reference, one for the Record); limited to 32 per item, 6 levels and 16 KiB, cycles stopped.
//!   An address is not embedded here: it shows "Open linked source".
//! - **Pictures** (DE39–DE48): a stored asset (`asset:{Record id}/{hash}`), an embedded picture
//!   (`data:` in base64), a web address or a local file; anything else shows nothing. Fetching and
//!   decoding are Content's (`World::image_source`: one fetch per source, a placeholder meanwhile).
//! - **Diagrams** (DE53–DE56): a `mermaid` block shows in a frame titled "Diagram", rendered on a
//!   worker ([`crate::diagram`]) and shown as a picture across the description's width; a
//!   failure shows its reason and the diagram's source. The last few renderings are kept, so a
//!   block built again (scrolled back into view) does not render again.
//! - **"Transclude…"** (DE69–DE71): a panel under the description with a field, "Insert
//!   transclusion" and "Cancel"; inserting appends `![[target]]` to the body as one text operation.

use crate::kit;
use crate::queries::RecordQuery;
use crate::view::OPEN_RECORD;
use lince_content::bus::{FieldId, RecordId, SubDemand, SubId};
use lince_content::image::ImageFit;
use lince_content::markdown::{self, Block, BlockKind, MdLook};
use lince_content::reactive::{Host, RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing, TextStyle, Visual};
use lince_content::view_state::PerItem;
use lince_content::vocab::ItemId;
use lince_content::world::World;
use rustc_hash::FxHashMap;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// The Source view's event (lince-insight): the payload is the address (`Arc<str>`); the Program
/// places a Source view that opens it.
pub const OPEN_SOURCE: &str = "open-source";

/// Transclusion's limits (DE58, DE64).
pub const EMBEDS_PER_ITEM: u32 = 32;
pub const EMBED_LEVELS: usize = 6;
pub const EMBED_TARGET_BYTES: usize = 8_192;
pub const EMBED_BODY_BYTES: usize = 16 * 1024;
/// Pictures' limits (DE44, DE51).
pub const PICTURE_BYTES: u64 = 8 << 20;
pub const ASSET_BYTES: u64 = 4 << 20;

pub const LOADING: &str = "Loading transclusion…";
pub const LIMIT: &str = "Transclusion limit reached.";
pub const CYCLE: &str = "Transclusion cycle stopped.";
pub const UNAVAILABLE: &str = "Record unavailable or access removed.";
pub const NO_BODY: &str = "Description unavailable.";
pub const TOO_LARGE: &str = "Description exceeds the transclusion size limit.";
pub const OPEN_LINKED: &str = "Open linked source";
pub const BAD_ASSET: &str = "Invalid description asset reference.";
pub const BAD_DATA: &str = "Image could not be loaded: Invalid embedded image";
pub const UNSUPPORTED_DATA: &str =
    "Image could not be loaded: Unsupported or oversized embedded image.";
/// How many rendered diagrams are kept for blocks built again.
const DIAGRAMS_KEPT: usize = 8;
pub const TRANSCLUDE_HINT: &str =
    "Transclude a Record by UID or slug. Its current description appears read only.";
pub const TRANSCLUDE_REFUSED: &str = "Enter a Record UID or slug.";
pub const READ_ONLY: &str = "The description is read only or disconnected.";
pub const TEXT_LIMIT: &str = "Description exceeds its text limit.";

/// A link's or a transclusion's target as it is looked up (DE35): surrounding spaces, a leading
/// "record:" and a leading "@" dropped.
pub fn clean(target: &str) -> &str {
    let t = target.trim();
    let t = t.strip_prefix("record:").unwrap_or(t).trim_start();
    t.strip_prefix('@').unwrap_or(t).trim()
}

/// Whether a cleaned target is an address, for the Source view (DE35): an http, https or file
/// URL; anything with "/" or "\\"; starting with "."; ending ".lingua" or holding ".lingua#";
/// starting "#".
pub fn is_address(t: &str) -> bool {
    t.contains('/')
        || t.contains('\\')
        || t.starts_with('.')
        || t.starts_with('#')
        || t.ends_with(".lingua")
        || t.contains(".lingua#")
        || ["http:", "https:", "file:"]
            .iter()
            .any(|s| t.starts_with(s))
}

/// The one lookup an item has at a time: the reference asked for, and its answer's query.
struct Lookup {
    sub: SubId,
    asked: Signal<Option<Arc<str>>>,
}

/// What the hooks keep, outside every item's rows.
#[derive(Default)]
pub struct Body {
    lookups: PerItem<Lookup>,
    /// The Record whose description an item shows ([`Body::root`]): the top of its embedding
    /// chain.
    roots: RefCell<FxHashMap<ItemId, RecordId>>,
    /// The Records above the body being built now, outermost first.
    chain: RefCell<Vec<RecordId>>,
    /// Live transclusions per item (DE58).
    embeds: RefCell<FxHashMap<ItemId, u32>>,
    /// The newest rendered diagrams, by source.
    diagrams: RefCell<Vec<(Arc<str>, crate::diagram::Rendered)>>,
}

impl Body {
    /// Item `item` shows the description of `record`.
    pub fn root(&self, item: ItemId, record: RecordId) {
        self.roots.borrow_mut().insert(item, record);
    }

    pub fn forget(&self, w: &mut World, item: ItemId) {
        self.lookups.forget(w, item);
        self.roots.borrow_mut().remove(&item);
        self.embeds.borrow_mut().remove(&item);
    }
}

/// Installs the hooks of rendered bodies in Content's state; returns what they keep.
pub fn install(w: &mut World) -> Rc<Body> {
    let body = Rc::new(Body::default());
    w.set_ext(body.clone());
    let b = body.clone();
    w.set_ext(Rc::new(markdown::OpenLink(Rc::new(
        move |w: &mut World, node, target: &str| open(w, &b, node, target),
    ))));
    let b = body.clone();
    w.set_ext(Rc::new(markdown::BlockHook(Rc::new(
        move |w: &mut World, row, block: &Block, look: &MdLook| build(w, &b, row, block, look),
    ))));
    body
}

fn emit_text(w: &mut World, event: &str, text: &str) {
    let (name, root) = (w.rt.event_name(event), w.rt.root());
    w.emit(root, name, Rc::new(Arc::<str>::from(text)));
}

fn emit_record(w: &mut World, record: RecordId) {
    let (name, root) = (w.rt.event_name(OPEN_RECORD), w.rt.root());
    w.emit(root, name, Rc::new(record));
}

fn demand(w: &World, names: &[&str]) -> SubDemand {
    let fields: Arc<[FieldId]> = names.iter().filter_map(|f| w.schema.id(f)).collect();
    SubDemand {
        live: true,
        window: 0..1,
        fields,
        keys_only: false,
    }
}

/// A link was opened (DE32–DE38): an address goes to the Source view; a Record's identity or
/// slug is found by the item's lookup and opened as its full view. A reference that names no
/// Record opens nothing.
pub fn open(w: &mut World, body: &Rc<Body>, node: NodeIdx, target: &str) {
    let t = clean(target);
    if t.is_empty() || t.len() > EMBED_TARGET_BYTES || t.contains('\0') || !w.rows.is_live(node) {
        return;
    }
    if is_address(t) {
        return emit_text(w, OPEN_SOURCE, t);
    }
    let item = w.rows.item[node as usize];
    let made = body.lookups.get(w, item).is_none();
    let lookup = body.lookups.get_or_make(w, item, |w| Lookup {
        sub: w.own_sub(),
        asked: w.signal(None),
    });
    if made {
        let (sub, asked) = (lookup.sub, lookup.asked);
        body.lookups.within(w, item, |w| {
            w.effect(move |w| {
                let keys = w.sub_keys(sub);
                if w.get(asked).is_none()
                    || !w
                        .store
                        .subs
                        .get(&sub)
                        .is_some_and(|s| s.rev > 0 || s.closed.is_some())
                {
                    return;
                }
                let found = keys.first().map(|k| w.sub_record(sub, *k).unwrap_or(*k));
                w.untrack(|w| {
                    w.set(asked, None);
                    w.unsubscribe(sub);
                    if let Some(record) = found {
                        emit_record(w, record);
                    }
                });
            });
        });
    }
    w.unsubscribe(lookup.sub);
    w.set(lookup.asked, Some(Arc::from(t)));
    let d = demand(w, &["head"]);
    w.open_query(
        item,
        lookup.sub,
        RecordQuery::Reference { text: t.into() }.to_query(),
        d,
    );
}

fn note(w: &mut World, parent: NodeIdx, look: &MdLook, colour: u32, text: &str) -> NodeIdx {
    let n = w.label(
        parent,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        TextStyle {
            colour,
            ..look.body
        },
        text,
    );
    w.semantics(
        n,
        Semantics {
            role: Role::Label,
            name: Some(text.into()),
            ..Default::default()
        },
    );
    n
}

fn frame(w: &mut World, row: NodeIdx, look: &MdLook, title: &str) -> NodeIdx {
    let f = w.node(
        row,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).pad(6.0).gap(4.0),
        Visual {
            border: 1.0,
            border_colour: look.rule,
            radius: 4.0,
            ..Visual::NONE
        },
    );
    w.semantics(
        f,
        Semantics {
            role: Role::Group,
            name: Some(title.into()),
            ..Default::default()
        },
    );
    let t = w.label(
        f,
        LayoutStyle::default(),
        TextStyle {
            size: (look.body.size * 0.85).round(),
            colour: look.muted,
            ..look.body
        },
        title,
    );
    w.semantics(
        t,
        Semantics {
            role: Role::Label,
            ..Default::default()
        },
    );
    f
}

/// The block hook: `true` when the block was built here.
fn build(w: &mut World, body: &Rc<Body>, row: NodeIdx, block: &Block, look: &MdLook) -> bool {
    match &block.kind {
        BlockKind::Embed { target } => {
            embed(w, body, row, target, look);
            true
        }
        BlockKind::Image { source } => picture(w, row, source, &block.text, look),
        BlockKind::Code { lang: Some(lang) } if lang.eq_ignore_ascii_case("wgsl") => {
            crate::shader_block::build(w, row, block.id, &block.text, look)
        }
        BlockKind::Code { lang: Some(lang) } if lang.eq_ignore_ascii_case("mermaid") => {
            diagram(w, body, row, &block.text, look);
            true
        }
        _ => false,
    }
}

/// A diagram (DE53–DE56): a frame titled "Diagram" (its source is its tooltip), "Rendering
/// diagram…" until the worker answers, then the picture across the frame's width, or the failure
/// with the source.
fn diagram(w: &mut World, body: &Rc<Body>, row: NodeIdx, source: &Arc<str>, look: &MdLook) {
    use crate::diagram::{RENDERING, Rendered, failure, render};
    let f = frame(w, row, look, "Diagram");
    kit::tip(w, f, source);
    let look = *look;
    let kept = body
        .diagrams
        .borrow()
        .iter()
        .find(|(s, _)| s == source)
        .map(|(_, r)| r.clone());
    let out: Signal<Option<Rendered>> = w.signal(kept.clone());
    if kept.is_none() {
        let (src, b, key) = (source.clone(), body.clone(), source.clone());
        let job = w.job(
            move || render(&src),
            move |w: &mut World, rendered: Rendered| {
                {
                    let mut kept = b.diagrams.borrow_mut();
                    kept.retain(|(s, _)| *s != key);
                    kept.push((key, rendered.clone()));
                    if kept.len() > DIAGRAMS_KEPT {
                        drop(kept.remove(0));
                    }
                }
                if w.rt_ref().signal_alive(out.id) {
                    w.set(out, Some(rendered));
                }
            },
        );
        w.on_cleanup(move |w| w.cancel_job(job));
    }
    let source = source.clone();
    w.effect(move |w| {
        let rendered = w.get(out);
        w.untrack(|w| match rendered {
            None => {
                note(w, f, &look, look.muted, RENDERING);
            }
            Some(Ok(png)) => {
                let key = w.image_from_bytes(png);
                let n = w.image(
                    f,
                    LayoutStyle::default().w(Sizing::Fill(1.0)).h(Sizing::Fit),
                    Visual::NONE,
                    key,
                    ImageFit::Contain,
                );
                w.semantics(
                    n,
                    Semantics {
                        role: Role::Image,
                        name: Some("Diagram".into()),
                        ..Default::default()
                    },
                );
            }
            Some(Err(why)) => {
                for line in failure(&source, &why).split('\n') {
                    let t = w.mono_label(f, LayoutStyle::default(), look.mono, line);
                    w.semantics(
                        t,
                        Semantics {
                            role: Role::Label,
                            ..Default::default()
                        },
                    );
                }
            }
        });
    });
}

/// A picture by its kind of source (DE40–DE48). `true`: built here, or shown as nothing at all
/// (DE41); `false`: Content's own.
fn picture(w: &mut World, row: NodeIdx, source: &str, alt: &str, look: &MdLook) -> bool {
    let source = source.trim();
    let fit = LayoutStyle::default().w(Sizing::Fill(1.0)).h(Sizing::Fit);
    let named = |w: &mut World, n: NodeIdx, name: &str| {
        w.semantics(
            n,
            Semantics {
                role: Role::Image,
                name: Some(name.into()),
                ..Default::default()
            },
        )
    };
    if let Some(reference) = source.strip_prefix("asset:") {
        let valid = reference.split_once('/').is_some_and(|(record, hash)| {
            !record.is_empty() && hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())
        });
        if valid && let Some(drawing) = w.ext::<lince_component_hosts::DrawingAsset>() {
            (drawing.0)(w, row, source, alt);
        } else if valid {
            let n = w.image_source(
                row,
                fit,
                Visual::NONE,
                source,
                ASSET_BYTES,
                ImageFit::Contain,
            );
            named(w, n, if alt.is_empty() { "Drawing" } else { alt });
        } else {
            note(w, row, look, kit::DANGER, BAD_ASSET);
        }
        return true;
    }
    let title = if alt.trim().is_empty() { "Image" } else { alt };
    if let Some(data) = source.strip_prefix("data:") {
        let f = frame(w, row, look, title);
        match embedded(data) {
            Ok(bytes) => {
                let key = w.image_from_bytes(bytes);
                let n = w.image(f, fit, Visual::NONE, key, ImageFit::Contain);
                named(w, n, title);
            }
            Err(why) => {
                note(w, f, look, kit::DANGER, why);
            }
        }
        return true;
    }
    let scheme = source.split_once(':').map(|(s, _)| s).filter(|s| {
        !s.is_empty()
            && s.len() > 1
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
    });
    match scheme {
        Some(s) if s.eq_ignore_ascii_case("http") || s.eq_ignore_ascii_case("https") => {
            let authority = source.split_once("://").map_or("", |(_, rest)| {
                rest.split(['/', '?', '#']).next().unwrap_or("")
            });
            if authority.is_empty() || authority.contains('@') {
                return true;
            }
        }
        Some(s) if s.eq_ignore_ascii_case("file") => {}
        Some(_) => return true,
        None if source.is_empty() => return true,
        None => {}
    }
    let f = frame(w, row, look, title);
    let n = w.image_source(
        f,
        fit,
        Visual::NONE,
        source,
        PICTURE_BYTES,
        ImageFit::Contain,
    );
    named(w, n, title);
    kit::tip(w, n, source);
    true
}

/// The bytes of a `data:` URL's picture (DE40, DE44): base64 of PNG, JPEG, GIF or WebP, at most
/// 8 MiB.
fn embedded(data: &str) -> Result<Arc<[u8]>, &'static str> {
    let (meta, payload) = data.split_once(',').ok_or(BAD_DATA)?;
    let mut parts = meta.split(';');
    let mime = parts.next().unwrap_or("").trim().to_ascii_lowercase();
    if !parts.any(|p| p.trim().eq_ignore_ascii_case("base64"))
        || !matches!(
            mime.as_str(),
            "image/png" | "image/jpeg" | "image/gif" | "image/webp"
        )
        || payload.len() as u64 > PICTURE_BYTES / 3 * 4 + 4
    {
        return Err(UNSUPPORTED_DATA);
    }
    let mut out: Vec<u8> = Vec::with_capacity(payload.len() / 4 * 3);
    let (mut acc, mut bits) = (0u32, 0u32);
    for b in payload.bytes() {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' | b'\n' | b'\r' | b' ' => continue,
            _ => return Err(BAD_DATA),
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    if out.is_empty() {
        return Err(BAD_DATA);
    }
    Ok(Arc::from(out))
}

/// A transclusion (DE57–DE68) under `row`.
fn embed(w: &mut World, body: &Rc<Body>, row: NodeIdx, target: &str, look: &MdLook) {
    let item = w.rows.item[row as usize];
    let col = w.node(
        row,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).pad(6.0).gap(4.0),
        Visual {
            border: 1.0,
            border_colour: look.rule,
            radius: 4.0,
            ..Visual::NONE
        },
    );
    w.semantics(
        col,
        Semantics {
            role: Role::Group,
            name: Some("Transclusion".into()),
            ..Default::default()
        },
    );
    let t: Arc<str> = Arc::from(clean(target));
    let mut chain = body.chain.borrow().clone();
    if chain.is_empty() {
        chain.extend(body.roots.borrow().get(&item).copied());
    }
    let look = *look;
    if t.is_empty() || t.len() > EMBED_TARGET_BYTES {
        note(w, col, &look, kit::DANGER, LIMIT);
        return;
    }
    let count = body.embeds.borrow().get(&item).copied().unwrap_or(0);
    if count >= EMBEDS_PER_ITEM || chain.len() >= EMBED_LEVELS {
        note(w, col, &look, kit::DANGER, LIMIT);
        let (b, t2) = (body.clone(), t.clone());
        kit::button(w, col, OPEN_LINKED, move |w| open(w, &b, col, &t2));
        return;
    }
    if is_address(&t) {
        note(w, col, &look, look.muted, &t);
        let (b, t2) = (body.clone(), t.clone());
        kit::button(w, col, OPEN_LINKED, move |w| open(w, &b, col, &t2));
        return;
    }
    *body.embeds.borrow_mut().entry(item).or_insert(0) += 1;
    let b = body.clone();
    w.on_cleanup(move |_| {
        if let Some(n) = b.embeds.borrow_mut().get_mut(&item) {
            *n = n.saturating_sub(1);
        }
    });
    let (find, shown) = (w.own_sub(), w.own_sub());
    let d = demand(w, &["head"]);
    w.open_query(
        item,
        find,
        RecordQuery::Reference { text: t.clone() }.to_query(),
        d,
    );
    w.on_cleanup(move |w| {
        w.unsubscribe(find);
        w.unsubscribe(shown);
    });
    let found = w.memo(move |w| {
        let keys = w.sub_keys(find);
        let answered = w
            .store
            .subs
            .get(&find)
            .is_some_and(|s| s.rev > 0 || s.closed.is_some());
        answered.then(|| keys.first().map(|k| w.sub_record(find, *k).unwrap_or(*k)))
    });
    let (head, text) = (w.schema.id("head"), w.schema.id("body"));
    let body = body.clone();
    let asked: Cell<Option<RecordId>> = Cell::new(None);
    let outer = col;
    let col = w.node(
        outer,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(4.0),
        Visual::NONE,
    );
    let sources = w.node(
        outer,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(4.0),
        Visual::NONE,
    );
    let above = chain.clone();
    w.effect(move |w| {
        let Some(Some(record)) = w.read(found) else {
            return;
        };
        if above.contains(&record) {
            return;
        }
        w.untrack(|w| {
            if let Some(card) = w.ext::<lince_component_hosts::RecordSourceCard>() {
                (card.0)(w, sources, record);
            }
        });
    });
    w.effect(move |w| {
        let record = match w.read(found) {
            None => {
                w.untrack(|w| note(w, col, &look, look.muted, LOADING));
                return;
            }
            Some(None) => {
                w.untrack(|w| note(w, col, &look, kit::DANGER, UNAVAILABLE));
                return;
            }
            Some(Some(record)) => record,
        };
        if chain.contains(&record) {
            let (b, t2) = (body.clone(), t.clone());
            w.untrack(|w| {
                note(w, col, &look, kit::DANGER, CYCLE);
                kit::button(w, col, OPEN_LINKED, move |w| open(w, &b, col, &t2));
            });
            return;
        }
        if asked.replace(Some(record)) != Some(record) {
            let d = demand(w, &["head", "body"]);
            w.untrack(|w| w.open_query(item, shown, RecordQuery::Record { record }.to_query(), d));
        }
        let _ = w.sub_keys(shown);
        let loaded = w
            .store
            .subs
            .get(&shown)
            .is_some_and(|s| s.rev > 0 || s.closed.is_some());
        let title = head
            .map(|f| w.cell(record, f).display())
            .filter(|s| !s.trim().is_empty());
        let source = text.map(|f| w.cell(record, f).display());
        let mut inner = chain.clone();
        inner.push(record);
        let body = body.clone();
        let t = t.clone();
        w.untrack(|w| {
            let name: String = title.as_deref().unwrap_or(&t).chars().take(256).collect();
            kit::button(w, col, &format!("{name} · Open Record"), move |w| {
                emit_record(w, record)
            });
            if !loaded {
                note(w, col, &look, look.muted, LOADING);
                return;
            }
            let Some(source) = source.filter(|s| !s.trim().is_empty()) else {
                note(w, col, &look, look.muted, NO_BODY);
                return;
            };
            if source.len() > EMBED_BODY_BYTES {
                note(w, col, &look, kit::DANGER, TOO_LARGE);
                return;
            }
            let blocks = markdown::parse(&source);
            let above = body.chain.replace(inner);
            w.markdown(
                col,
                LayoutStyle::column().w(Sizing::Fill(1.0)),
                &blocks,
                &look,
                None,
            );
            *body.chain.borrow_mut() = above;
        });
    });
}

/// The "Transclude…" panels of one description (DE69–DE71): each press of the button adds one.
pub struct Panels {
    open: Signal<Vec<u32>>,
    next: Cell<u32>,
}

impl Panels {
    pub fn new(w: &mut World) -> Panels {
        Panels {
            open: w.signal(Vec::new()),
            next: Cell::new(0),
        }
    }

    /// "Transclude…": one more panel.
    pub fn add(&self, w: &mut World) {
        let mut open = w.peek(self.open).unwrap_or_default();
        open.push(self.next.replace(self.next.get() + 1));
        w.set(self.open, open);
    }
}

/// The target a typed text inserts (DE70): trimmed, without leading "@" and "#"; none when empty
/// or holding "[", "]", "|", ":", "/", "\\" or a line break.
pub fn transclusion_target(text: &str) -> Option<&str> {
    let t = text.trim().trim_start_matches(['@', '#']).trim();
    (!t.is_empty() && !t.contains(['[', ']', '|', ':', '/', '\\', '\n', '\r'])).then_some(t)
}

/// The panels under a description of `record` (DE69): the sentence, a field of at most 256
/// characters, "Insert transclusion" and "Cancel". Inserting appends a blank line, `![[target]]`
/// and a line break to the body, as one operation of its text session, and closes the panel.
pub fn panels(
    w: &mut World,
    parent: NodeIdx,
    record: RecordId,
    body: FieldId,
    max_chars: usize,
    panels: &Rc<Panels>,
) {
    let p = panels.clone();
    let open = panels.open;
    kit::keyed(
        w,
        parent,
        move |w| w.get(open),
        move |w, parent, id| {
            let col = w.node(
                parent,
                NodeKind::Box,
                LayoutStyle::column().w(Sizing::Fill(1.0)).pad(6.0).gap(4.0),
                Visual {
                    border: 1.0,
                    border_colour: kit::BORDER,
                    radius: 4.0,
                    ..Visual::NONE
                },
            );
            w.semantics(
                col,
                Semantics {
                    role: Role::Group,
                    name: Some("Transclude".into()),
                    ..Default::default()
                },
            );
            kit::label(w, col, kit::SMALL, kit::MUTED, TRANSCLUDE_HINT);
            let field = kit::input(w, col, "Record UID or slug", 256);
            let said: Signal<Arc<str>> = w.signal(Arc::from(""));
            kit::status(w, col, move |w| w.get(said));
            let close = {
                let p = p.clone();
                move |w: &mut World| {
                    let left: Vec<u32> = w
                        .peek(p.open)
                        .unwrap_or_default()
                        .into_iter()
                        .filter(|k| *k != id)
                        .collect();
                    w.set(p.open, left);
                }
            };
            let row = kit::row(w, col, 12.0);
            let c = close.clone();
            let insert = move |w: &mut World| {
                let typed = kit::field_text(w, field);
                let Some(target) = transclusion_target(&typed) else {
                    return w.set(said, Arc::from(TRANSCLUDE_REFUSED));
                };
                let now = w.store.peek(record, body).display();
                let addition = format!("\n\n![[{target}]]\n");
                if now.chars().count() + addition.chars().count() > max_chars {
                    return w.set(said, Arc::from(TEXT_LIMIT));
                }
                if !w.edit_text(record, body, now.len(), 0, &addition) {
                    return w.set(said, Arc::from(READ_ONLY));
                }
                c(w);
            };
            let i = insert.clone();
            kit::button(w, row, "Insert transclusion", move |w| i(w));
            kit::on_submit(w, field, insert);
            kit::button(w, row, kit::tr(kit::Tr::Cancel), close);
            col
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_are_cleaned_and_told_apart() {
        assert_eq!(clean("  record:@ana "), "ana");
        assert_eq!(clean("@r_01"), "r_01");
        for address in [
            "https://example.org",
            "notes/a.md",
            ".hidden",
            "#part",
            "guide.lingua",
            "guide.lingua#top",
            "a\\b",
            "file:x",
        ] {
            assert!(is_address(address), "{address}");
        }
        for reference in ["ana", "r_01HZX", "a-slug_1"] {
            assert!(!is_address(reference), "{reference}");
        }
    }

    #[test]
    fn an_embedded_picture_is_base64_of_a_picture_type() {
        assert_eq!(&*embedded("image/png;base64,aGk=").expect("bytes"), b"hi");
        assert_eq!(
            &*embedded("image/webp;charset=x;base64,aGk").expect("no padding"),
            b"hi"
        );
        assert_eq!(embedded("text/plain;base64,aGk="), Err(UNSUPPORTED_DATA));
        assert_eq!(
            embedded("image/png,aGk="),
            Err(UNSUPPORTED_DATA),
            "not base64"
        );
        assert_eq!(embedded("image/png;base64,a*k="), Err(BAD_DATA));
        assert_eq!(embedded("image/png;base64"), Err(BAD_DATA), "no payload");
    }

    #[test]
    fn a_transclusion_target_is_an_identity_or_a_slug() {
        assert_eq!(transclusion_target("  @#r_1 "), Some("r_1"));
        assert_eq!(transclusion_target("a-slug"), Some("a-slug"));
        for refused in ["", "  ", "a/b", "a:b", "[[x]]", "a|b", "a\nb", "a\\b"] {
            assert_eq!(transclusion_target(refused), None, "{refused:?}");
        }
    }
}
