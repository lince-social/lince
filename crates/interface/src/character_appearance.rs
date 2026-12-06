//! The "Supplied character" section of the edit panel's Workspaces tab: Workspace stage 036's
//! exhibit in the Laboratory's Showoff workspace (and every other workspace).
//!
//! "Open the supplied character" starts a new model store in the Program's data directory
//! holding `lince_scene::doc::character::starter_character`: the supplied starter character, a
//! body with a jacket, hair and a shoulder bag on anchors, placed twice. A copy and one of its
//! worn items are selected; the item's declared parameters are offered and nothing else: the
//! materials it may take, its size within its range, the anchors it may attach to. A change is
//! one edit accepted by the store: the copy takes a variant of the shared definition, addressed
//! by its source and operation list (D07.4), and the shared definition is never edited; a change
//! the other copy already has reuses its variant, and a variant left unused is removed in the
//! same edit. Undo applies the edit's inverse as a new edit. "Reopen" opens the store again.
//!
//! Under the controls, each copy's look, what differs between them, and whether the shared
//! definitions are as supplied, read from the store's document.
//!
//! Every command runs as a job with the store (files are written off the Content thread). The
//! section is hosted by the edit panel through `lince_component_hosts::CharacterAppearancePage`.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::look::{self, BODY, INK, MUTED, SMALL};
use lince_journal::model::{Edit, ModelStore};
use lince_scene::doc::character::{self, Change, Starter};
use lince_scene::doc::{self, DocOp, Document};
use lince_scene::ids::{RevisionId, SlotId};
use lince_scene::model::Text;

pub const HEADING: &str = "Supplied character";
pub const CLOSE: &str = "Close supplied character";
pub const STATUS: &str = "Supplied character status";
pub const OPEN: &str = "Open the supplied character";
pub const REOPEN: &str = "Reopen the supplied character";
pub const UNDO: &str = "Undo appearance edit";
pub const REDO: &str = "Redo appearance edit";
pub const SIZE: &str = "Size (×)";
pub const APPLY_SIZE: &str = "Apply size to selected item";
const ABOUT: &str = "Two copies of one supplied character. Change a declared material, size or attachment of one copy: it takes a variant of the shared definition, saved in the store, and the shared definition stays as supplied.";
const READY: &str = "Open the supplied character to place two copies of it.";
pub const OPENED: &str = "Opened the supplied character: two copies of one shared definition.";
pub const EDITING_COPY: &str = "Editing this copy.";
pub const EDITING_ITEM: &str = "Editing this item's declared parameters.";
pub const UNDONE: &str = "Undid the appearance edit.";
pub const REDONE: &str = "Redid the appearance edit.";
const NOTHING_TO_UNDO: &str = "No appearance edit to undo.";
const NOTHING_TO_REDO: &str = "No appearance edit to redo.";
const NOT_OPEN: &str = "Open the supplied character first.";
const NOTHING_TO_REOPEN: &str = "No supplied character to reopen. Open it first.";
const SELECT_COPY: &str = "Select a copy.";
const SELECT_ITEM: &str = "Select a worn item.";
const NO_COPY: &str = "That copy is unavailable.";
const NO_ITEM: &str = "That item has no declared parameters.";
const NOT_A_SIZE: &str = "Type the size as a number, such as 1.1.";
const BUSY: &str = "Still working on the last request.";
/// The store's folder in the Program's data directory.
const FOLDER: &str = "showoff-character";
/// The undo steps the section keeps.
const UNDO_STEPS: usize = 16;
/// The longest text the size field takes.
const MAX_FIELD: usize = 32;

/// "Reopened the supplied character: {copies} copies, {variants} variant definitions."
pub fn reopened(copies: usize, variants: usize) -> String {
    format!("Reopened the supplied character: {copies} copies, {variants} variant definitions.")
}

/// What a change of copy `n` did.
fn changed(n: usize, how: How) -> String {
    match how {
        How::NewVariant => {
            format!("Changed copy {n}: it now uses a new variant of the shared definition.")
        }
        How::Merged => {
            format!("Changed copy {n}: it now uses the same variant as another copy.")
        }
        How::Shared => format!("Changed copy {n}: it uses the shared definition again."),
    }
}

/// How a change placed its copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum How {
    NewVariant,
    Merged,
    Shared,
}

/// "Character copy 1" or "Selected character copy 1".
pub fn copy_caption(n: usize, selected: bool) -> String {
    if selected {
        format!("Selected character copy {n}")
    } else {
        format!("Character copy {n}")
    }
}

/// "Worn item Jacket" or "Selected worn item Jacket".
pub fn item_caption(name: &str, selected: bool) -> String {
    if selected {
        format!("Selected worn item {name}")
    } else {
        format!("Worn item {name}")
    }
}

/// What the user asked of the section.
#[derive(Clone, Debug, PartialEq)]
enum Action {
    Open,
    Reopen,
    Copy(SlotId),
    Item(SlotId),
    Material(RevisionId),
    /// The size as typed.
    Size(String),
    Attach(SlotId),
    Undo,
    Redo,
}

/// What the section keeps of the store.
#[derive(Default)]
struct State {
    store: Option<ModelStore>,
    copy: Option<SlotId>,
    item: Option<SlotId>,
    /// The inverses of the accepted edits, newest last, and of the undone ones.
    undo: Vec<Vec<DocOp>>,
    redo: Vec<Vec<DocOp>>,
}

/// A button the section shows and what it sends.
#[derive(Clone, Debug, PartialEq)]
struct Choice {
    caption: String,
    action: Action,
}

/// The selected item's declared parameters.
#[derive(Clone, Debug, PartialEq)]
struct Parameters {
    /// "Bag of copy 1: Bag in Leather · size 1 · on Back".
    now: String,
    materials: Vec<Choice>,
    /// "Size from 0.8 to 1.25".
    range: String,
    size: String,
    anchors: Vec<Choice>,
}

/// What the section shows, read from the store's document after each command.
#[derive(Clone, Debug, Default, PartialEq)]
struct View {
    /// "Supplied character store: 2 copies · 11 definitions · revision …".
    store: Option<String>,
    can_undo: bool,
    can_redo: bool,
    copies: Vec<Choice>,
    /// "Character copy 1 look: …".
    looks: Vec<String>,
    /// What differs between the copies.
    compare: String,
    /// Whether the shared definitions are as supplied, and how many variants the store holds.
    shared: String,
    items: Vec<Choice>,
    parameters: Option<Parameters>,
}

/// What the section keeps across its builds.
struct Kept {
    shown: Signal<bool>,
    status: Signal<Arc<str>>,
    view: Signal<Arc<View>>,
    /// `None` while a command runs on a worker with it.
    state: RefCell<Option<Box<State>>>,
    dir: PathBuf,
}

/// Installs the section's builder for the edit panel's Workspaces tab; the store is kept in the
/// Program's data directory `data`.
pub fn install(w: &mut World, data: &Path) {
    let root = w.rt.root();
    let (shown, status, view) = w.within(root, |w| {
        (
            w.signal(false),
            w.signal(Arc::<str>::from(READY)),
            w.signal(Arc::new(View::default())),
        )
    });
    let kept = Rc::new(Kept {
        shown,
        status,
        view,
        state: RefCell::new(Some(Box::default())),
        dir: data.join(FOLDER),
    });
    w.set_ext(Rc::new(lince_component_hosts::CharacterAppearancePage(
        Rc::new(move |w: &mut World, parent: NodeIdx| section(w, parent, &kept)),
    )));
}

/// Collapsed, one button; open, the controls, the looks and the status.
fn section(w: &mut World, parent: NodeIdx, kept: &Rc<Kept>) {
    let holder = look::column(w, parent, 6.0);
    let kept = kept.clone();
    w.effect(move |w| {
        let shown = kept.shown;
        if !w.get(shown) {
            w.untrack(|w| {
                look::button(w, holder, HEADING, move |w| w.set(shown, true));
            });
            return;
        }
        let v = w.get(kept.view);
        let k = kept.clone();
        w.untrack(|w| draw(w, holder, &k, &v));
    });
}

fn button(w: &mut World, parent: NodeIdx, kept: &Rc<Kept>, caption: &str, action: Action) {
    let k = kept.clone();
    look::button(w, parent, caption, move |w| send(w, &k, action.clone()));
}

fn draw(w: &mut World, holder: NodeIdx, kept: &Rc<Kept>, v: &View) {
    let shown = kept.shown;
    look::heading(w, holder, HEADING);
    look::button(w, holder, CLOSE, move |w| w.set(shown, false));
    look::paragraph(w, holder, SMALL, MUTED, ABOUT);
    button(w, holder, kept, OPEN, Action::Open);
    button(w, holder, kept, REOPEN, Action::Reopen);
    let status = kept.status;
    look::status(w, holder, STATUS, move |w| w.get(status));
    let Some(line) = &v.store else { return };
    look::paragraph(w, holder, BODY, INK, line);
    if v.can_undo {
        button(w, holder, kept, UNDO, Action::Undo);
    }
    if v.can_redo {
        button(w, holder, kept, REDO, Action::Redo);
    }
    for c in &v.copies {
        button(w, holder, kept, &c.caption, c.action.clone());
    }
    for line in &v.looks {
        look::paragraph(w, holder, SMALL, MUTED, line);
    }
    look::paragraph(w, holder, SMALL, MUTED, &v.compare);
    look::paragraph(w, holder, SMALL, MUTED, &v.shared);
    for c in &v.items {
        button(w, holder, kept, &c.caption, c.action.clone());
    }
    let Some(p) = &v.parameters else { return };
    look::paragraph(w, holder, SMALL, MUTED, &p.now);
    for c in &p.materials {
        button(w, holder, kept, &c.caption, c.action.clone());
    }
    look::label(w, holder, SMALL, MUTED, &p.range);
    look::label(w, holder, SMALL, MUTED, SIZE);
    let field = look::input(
        w,
        holder,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        SIZE,
        &p.size,
        MAX_FIELD,
    );
    let k = kept.clone();
    look::button(w, holder, APPLY_SIZE, move |w| {
        let typed = look::field_text(w, field);
        send(w, &k, Action::Size(typed));
    });
    for c in &p.anchors {
        button(w, holder, kept, &c.caption, c.action.clone());
    }
}

/// Runs `action` as a job with the store; when it ends the status and the view follow.
fn send(w: &mut World, kept: &Rc<Kept>, action: Action) {
    let taken = kept.state.borrow_mut().take();
    let Some(mut state) = taken else {
        w.set(kept.status, Arc::from(BUSY));
        return;
    };
    let dir = kept.dir.clone();
    let k = kept.clone();
    let _ = w.job(
        move || {
            let said = run(&mut state, &action, &dir);
            let view = view(&state);
            (state, said, view)
        },
        move |w: &mut World, (state, said, view): (Box<State>, Result<String, String>, View)| {
            *k.state.borrow_mut() = Some(state);
            let (Ok(text) | Err(text)) = said;
            w.set(k.status, Arc::from(text));
            w.set(k.view, Arc::new(view));
        },
    );
}

fn document(s: &State) -> Result<&Document, String> {
    s.store
        .as_ref()
        .map(ModelStore::document)
        .ok_or_else(|| NOT_OPEN.to_string())
}

/// Accepts `ops` as one edit.
fn accept(s: &mut State, ops: Vec<DocOp>) -> Result<(), String> {
    let store = s.store.as_mut().ok_or(NOT_OPEN)?;
    store
        .accept(&Edit {
            request: Text::from(nucleus::new_uid("request")),
            actor: None,
            ops,
        })
        .map_err(|e| e.to_string())?;
    if store.snapshot_due() {
        store.snapshot().map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Accepts `ops` as one user edit: its inverse becomes the newest undo step.
fn record(s: &mut State, ops: Vec<DocOp>) -> Result<(), String> {
    let inverse = doc::inverses(&ops);
    accept(s, ops)?;
    if s.undo.len() == UNDO_STEPS {
        s.undo.remove(0);
    }
    s.undo.push(inverse);
    s.redo.clear();
    Ok(())
}

/// The first declared item: what is selected after opening.
fn first_item() -> Option<SlotId> {
    character::declared().first().map(|d| d.slot)
}

/// Changes the selected item of the selected copy as `make` says.
fn change(s: &mut State, make: impl FnOnce(SlotId) -> Change) -> Result<String, String> {
    let copy = s.copy.ok_or(SELECT_COPY)?;
    let item = s.item.ok_or(SELECT_ITEM)?;
    let doc = document(s)?;
    let ops = character::customize(doc, copy, make(item)).map_err(|e| e.to_string())?;
    let n = character::copies(doc)
        .iter()
        .position(|c| *c == copy)
        .map_or(0, |i| i + 1);
    let target = character::placed(&ops, copy);
    let how = if target == Some(Starter::ids().character) {
        How::Shared
    } else if ops
        .iter()
        .any(|op| matches!(op, DocOp::Define { key, .. } if Some(*key) == target))
    {
        How::NewVariant
    } else {
        How::Merged
    };
    record(s, ops)?;
    Ok(changed(n, how))
}

fn run(s: &mut State, action: &Action, dir: &Path) -> Result<String, String> {
    match action {
        Action::Open => {
            // The store there is closed first: it holds the folder's lock.
            *s = State::default();
            if dir.exists() {
                std::fs::remove_dir_all(dir).map_err(|e| e.to_string())?;
            }
            let (doc, copies) = character::starter_character();
            let store = ModelStore::create_dir(dir, doc).map_err(|e| e.to_string())?;
            s.store = Some(store);
            s.copy = Some(copies[0]);
            s.item = first_item();
            Ok(OPENED.into())
        }
        Action::Reopen => {
            *s = State::default();
            if !dir.join("chunks").is_dir() {
                return Err(NOTHING_TO_REOPEN.into());
            }
            let (store, _) = ModelStore::open_dir(dir).map_err(|e| e.to_string())?;
            let copies = character::copies(store.document());
            let variants = character::variants(store.document());
            s.copy = copies.first().copied();
            s.item = first_item();
            s.store = Some(store);
            Ok(reopened(copies.len(), variants))
        }
        Action::Copy(slot) => {
            if !character::copies(document(s)?).contains(slot) {
                return Err(NO_COPY.into());
            }
            s.copy = Some(*slot);
            Ok(EDITING_COPY.into())
        }
        Action::Item(slot) => {
            document(s)?;
            if !character::declared().iter().any(|d| d.slot == *slot) {
                return Err(NO_ITEM.into());
            }
            s.item = Some(*slot);
            Ok(EDITING_ITEM.into())
        }
        Action::Material(material) => change(s, |item| Change::Material {
            item,
            material: *material,
        }),
        Action::Size(typed) => {
            let size = typed
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
                .ok_or(NOT_A_SIZE)?;
            change(s, |item| Change::Size { item, size })
        }
        Action::Attach(anchor) => change(s, |item| Change::Attach {
            item,
            anchor: *anchor,
        }),
        Action::Undo | Action::Redo => {
            let undo = matches!(action, Action::Undo);
            let steps = if undo { &mut s.undo } else { &mut s.redo };
            let ops = steps.pop().ok_or(if undo {
                NOTHING_TO_UNDO
            } else {
                NOTHING_TO_REDO
            })?;
            let inverse = doc::inverses(&ops);
            if let Err(e) = accept(s, ops.clone()) {
                let steps = if undo { &mut s.undo } else { &mut s.redo };
                steps.push(ops);
                return Err(e);
            }
            if undo {
                s.redo.push(inverse);
            } else {
                s.undo.push(inverse);
            }
            Ok(if undo { UNDONE } else { REDONE }.into())
        }
    }
}

/// The name of a definition of the document.
fn name(doc: &Document, key: RevisionId) -> String {
    doc.definitions
        .get(&key)
        .map_or_else(String::new, |d| d.name.to_string())
}

fn view(s: &State) -> View {
    let Some(store) = &s.store else {
        return View::default();
    };
    let doc = store.document();
    let ids = Starter::ids();
    let copies = character::copies(doc);
    let definition = |slot: &SlotId| doc.placements.get(slot).map(|p| p.definition);
    let looks = copies
        .iter()
        .enumerate()
        .filter_map(|(i, c)| {
            let key = definition(c)?;
            Some(format!(
                "Character copy {} look: {}",
                i + 1,
                character::describe(doc, key)
            ))
        })
        .collect();
    let compare = match (
        copies.first().and_then(definition),
        copies.get(1).and_then(definition),
    ) {
        (Some(a), Some(b)) => {
            let differ = character::differences(doc, a, b);
            if differ.is_empty() {
                "The two copies look the same.".to_string()
            } else {
                format!("The two copies differ in: {}.", differ.join(", "))
            }
        }
        _ => "There are fewer than two copies to compare.".to_string(),
    };
    let shared = format!(
        "Shared definition {}: {} · {} variant definitions in the store",
        name(doc, ids.character),
        if character::shared_unchanged(doc) {
            "unchanged, as supplied"
        } else {
            "changed"
        },
        character::variants(doc)
    );
    let declared = character::declared();
    let items = declared
        .iter()
        .map(|d| Choice {
            caption: item_caption(d.name, s.item == Some(d.slot)),
            action: Action::Item(d.slot),
        })
        .collect();
    let parameters = s.copy.zip(s.item).and_then(|(copy, item)| {
        let d = declared.iter().find(|d| d.slot == item)?;
        let key = definition(&copy)?;
        let n = copies.iter().position(|c| *c == copy)? + 1;
        let worn = character::look(doc, key)
            .into_iter()
            .find(|(slot, _)| *slot == item)
            .and_then(|(_, worn)| worn);
        let materials = d
            .materials
            .iter()
            .map(|m| Choice {
                caption: format!("Use material {}", name(doc, *m)),
                action: Action::Material(*m),
            })
            .collect();
        let anchors = if d.anchors.len() > 1 {
            d.anchors
                .iter()
                .map(|a| Choice {
                    caption: format!("Attach to {}", character::anchor_name(*a)),
                    action: Action::Attach(*a),
                })
                .collect()
        } else {
            Vec::new()
        };
        Some(Parameters {
            now: format!(
                "{} of copy {n}: {}",
                d.name,
                character::worn_text(doc, d, worn.as_ref())
            ),
            materials,
            range: format!(
                "Size from {} to {}",
                character::size_text(d.size[0]),
                character::size_text(d.size[1])
            ),
            size: worn.map_or_else(String::new, |w| character::size_text(w.size)),
            anchors,
        })
    });
    View {
        store: Some(format!(
            "Supplied character store: {} copies · {} definitions · revision {}",
            copies.len(),
            doc.definitions.len(),
            store.revision().short()
        )),
        can_undo: !s.undo.is_empty(),
        can_redo: !s.redo.is_empty(),
        copies: copies
            .iter()
            .enumerate()
            .map(|(i, c)| Choice {
                caption: copy_caption(i + 1, s.copy == Some(*c)),
                action: Action::Copy(*c),
            })
            .collect(),
        looks,
        compare,
        shared,
        items,
        parameters,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "lince-character-{name}-{}-{}",
            std::process::id(),
            lince_scene::Pid::generate()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn caption_of(choices: &[Choice], caption: &str) -> Action {
        choices
            .iter()
            .find(|c| c.caption == caption)
            .map(|c| c.action.clone())
            .unwrap_or_else(|| panic!("no {caption} among {choices:?}"))
    }

    /// The completion check of stage 036 through the section: a garment changed on one of two
    /// copies, saved and reopened; the looks compare and the shared definition is unchanged.
    #[test]
    fn a_garment_of_one_copy_changes_saves_reopens_and_compares() {
        let dir = scratch("garment");
        let mut s = State::default();
        assert_eq!(
            run(&mut s, &Action::Reopen, &dir),
            Err(NOTHING_TO_REOPEN.to_string())
        );
        assert_eq!(run(&mut s, &Action::Open, &dir), Ok(OPENED.to_string()));
        let v = view(&s);
        assert_eq!(
            v.copies.iter().map(|c| &*c.caption).collect::<Vec<_>>(),
            ["Selected character copy 1", "Character copy 2"]
        );
        assert_eq!(v.compare, "The two copies look the same.");
        let p = v.parameters.clone().expect("the jacket's parameters");
        assert_eq!(
            p.materials.iter().map(|c| &*c.caption).collect::<Vec<_>>(),
            [
                "Use material Cotton",
                "Use material Wool",
                "Use material Denim"
            ]
        );
        assert_eq!(p.range, "Size from 0.9 to 1.2");
        assert!(p.anchors.is_empty(), "the jacket has one anchor");

        let wool = caption_of(&p.materials, "Use material Wool");
        assert_eq!(run(&mut s, &wool, &dir), Ok(changed(1, How::NewVariant)));
        let v = view(&s);
        assert_eq!(v.compare, "The two copies differ in: Jacket material.");
        assert!(v.looks[0].starts_with("Character copy 1 look: Jacket in Wool"));
        assert!(v.looks[1].starts_with("Character copy 2 look: Jacket in Cotton"));
        assert!(v.shared.contains("unchanged, as supplied"), "{}", v.shared);
        assert!(v.shared.ends_with("2 variant definitions in the store"));

        let reopened_line = run(&mut s, &Action::Reopen, &dir).expect("reopened");
        assert_eq!(reopened_line, reopened(2, 2));
        let v = view(&s);
        assert_eq!(v.compare, "The two copies differ in: Jacket material.");
        assert!(v.shared.contains("unchanged, as supplied"));

        // The other copy changed alike shares the variant; the bag's attachment and size follow
        // its declaration.
        let second = caption_of(&v.copies, "Character copy 2");
        run(&mut s, &second, &dir).expect("selected");
        assert_eq!(run(&mut s, &wool, &dir), Ok(changed(2, How::Merged)));
        assert_eq!(view(&s).compare, "The two copies look the same.");
        let bag = caption_of(&view(&s).items, "Worn item Bag");
        run(&mut s, &bag, &dir).expect("selected");
        let p = view(&s).parameters.expect("the bag's parameters");
        let hip = caption_of(&p.anchors, "Attach to Hip");
        assert_eq!(run(&mut s, &hip, &dir), Ok(changed(2, How::NewVariant)));
        assert_eq!(
            run(&mut s, &Action::Size("2".into()), &dir),
            Err("Choose a size from 0.8 to 1.25.".to_string())
        );
        assert_eq!(
            run(&mut s, &Action::Size("big".into()), &dir),
            Err(NOT_A_SIZE.to_string())
        );
        assert_eq!(
            view(&s).compare,
            "The two copies differ in: Bag attachment."
        );
        assert_eq!(run(&mut s, &Action::Undo, &dir), Ok(UNDONE.to_string()));
        assert_eq!(view(&s).compare, "The two copies look the same.");
        assert!(view(&s).can_redo);
        drop(s);
        std::fs::remove_dir_all(&dir).expect("removed");
    }
}
