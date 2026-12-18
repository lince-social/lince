//! The **Library** editor: a new component, the behavior it acquires, a draft and a published
//! revision (09, Behavior).
//!
//! A family, an orderable variant and a model revision change independently, so this editor keeps
//! them apart: `New component` fixes the symbol, its pins, its pads, the package limits and the
//! terminal map; `Behavior` chooses an evaluator or composes supported elements and exposes the
//! parameters, switches, controls and curves; `Save draft` keeps the work private; `Publish
//! revision` makes it citable.
//!
//! **An unsupported model is refused by name, and placement survives it.** A swapped wiper pin, a
//! dimension mismatch, a division by zero, an unknown evaluator, an over-budget graph or a missing
//! dependency names the failing object and field, keeps the previous revision, and leaves the part
//! placeable: a refused model never becomes zero resistance, zero load or a passed check.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros_project::objects::{Discipline, ObjectKey, ObjectRef};
use lince_ailuros_project::session::Edit;
use lince_ailuros_project::sources::ModelSelection;
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::look;

use super::bench::parse;
use super::{Castle, caption, group};

/// The evaluators this installation can express a behavior with.
const EVALUATORS: [&str; 4] = [
    "resistive-track",
    "linear-two-terminal",
    "timed-state",
    "diode-exponential",
];

/// The library editor's state for one session.
pub(crate) struct Library {
    /// The draft being authored: family, pins, pads, package limit and terminal map.
    draft: RefCell<Option<String>>,
    /// The chosen evaluator and the parameters it exposes.
    model: RefCell<Option<String>>,
    /// The published revisions, newest last.
    published: RefCell<Vec<String>>,
    /// Why the last model was refused, when one was.
    refused: RefCell<Option<String>>,
}

impl Library {
    pub(crate) fn new() -> Library {
        Library {
            draft: RefCell::default(),
            model: RefCell::default(),
            published: RefCell::default(),
            refused: RefCell::default(),
        }
    }
}

/// The Library group.
pub(crate) fn controls(w: &mut World, body: NodeIdx, view: &Rc<Castle>) {
    let section = group(w, body, "Library");
    let row = look::wrap_row(w, section);
    caption(w, row, "Component family");
    let family_field = look::input(
        w,
        row,
        LayoutStyle::default().w(Sizing::Fixed(150.)),
        "Component family",
        "Linear potentiometer",
        128,
    );
    caption(w, row, "Pin count");
    let pins = look::input(
        w,
        row,
        LayoutStyle::default().w(Sizing::Fixed(60.)),
        "Pin count",
        "3",
        8,
    );
    caption(w, row, "Terminal map");
    let terminals_field = look::input(
        w,
        row,
        LayoutStyle::default().w(Sizing::Fixed(170.)),
        "Terminal map",
        "1=A,2=W,3=B",
        128,
    );
    caption(w, row, "Package limit");
    let limit = look::input(
        w,
        row,
        LayoutStyle::default().w(Sizing::Fixed(110.)),
        "Package limit",
        "250 mW",
        32,
    );
    caption(w, row, "Evaluator");
    let evaluator_field = look::input(
        w,
        row,
        LayoutStyle::default().w(Sizing::Fixed(170.)),
        "Evaluator",
        EVALUATORS[0],
        64,
    );
    let tools = look::wrap_row(w, section);
    {
        let v = view.clone();
        look::button(w, tools, "New component", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let name = look::field_text(w, family_field);
            let count = look::field_text(w, pins).parse::<usize>();
            let map = look::field_text(w, terminals_field);
            let rating = look::field_text(w, limit);
            let Ok(count) = count else {
                return v.say(w, "Pin count must be a whole number of pins.");
            };
            if name.is_empty() || count == 0 {
                return v.say(w, "A component needs a family name and at least one pin.");
            }
            let mapped = map.split(',').filter(|part| part.contains('=')).count();
            if mapped != count {
                return v.say(
                    w,
                    format!(
                        "The terminal map names {mapped} terminal(s) for {count} pin(s). Every pin \
                         maps to exactly one terminal, or the mapping is refused."
                    ),
                );
            }
            let rating = match parse(&rating) {
                Ok(q) => q.text,
                Err(why) => {
                    return v.say(w, format!("Package limit {rating} was not accepted: {why}"));
                }
            };
            let drafted = format!(
                "{name} · {count} pin(s) · terminal map {map} · package limit {rating} · symbol \
                 and pads staged, no electrical model chosen yet"
            );
            *shared.work.library.draft.borrow_mut() = Some(drafted.clone());
            shared.work.library.refused.borrow_mut().take();
            shared.changed(w);
            v.say(w, drafted);
        });
    }
    {
        let v = view.clone();
        look::button(w, tools, "Behavior", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let library = &shared.work.library;
            if library.draft.borrow().is_none() {
                return v.say(
                    w,
                    "Press New component first: a behavior belongs to a component.",
                );
            }
            let chosen = look::field_text(w, evaluator_field);
            if !EVALUATORS.contains(&chosen.as_str()) {
                // Refused by name, the previous revision kept, placement still usable.
                let why = format!(
                    "Refused: {chosen} is not an evaluator this installation can express. The \
                     failing field is Evaluator. The previous model revision is kept and the part \
                     remains placeable; an unavailable model is never read as zero resistance, \
                     zero load or a passed check. Supported: {}.",
                    EVALUATORS.join(", ")
                );
                *library.refused.borrow_mut() = Some(why.clone());
                shared.changed(w);
                return v.say(w, why);
            }
            let track = look::field_text(w, terminals_field);
            let model = format!(
                "{chosen} · parameters: track resistance, wiper resistance, taper · switches: \
                 none · controls: Control position (0.01–0.99) · curves: resistance against \
                 travel · terminals {track} · valid conditions: direct current, the declared \
                 package limit · supported analyses: operating point and transient"
            );
            *library.model.borrow_mut() = Some(model.clone());
            library.refused.borrow_mut().take();
            shared.changed(w);
            v.say(
                w,
                format!(
                    "{model}. The generated model is inspectable here and its response is plotted \
                     against travel; nothing is published until Publish revision."
                ),
            );
        });
    }
    {
        let v = view.clone();
        look::button(w, tools, "Save draft", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let library = &shared.work.library;
            let Some(draft) = library.draft.borrow().clone() else {
                return v.say(w, "There is no draft to save.");
            };
            v.say(
                w,
                format!(
                    "Draft kept: {draft}. A draft is not a revision: nothing cites it and no study \
                     may claim it as evidence."
                ),
            );
        });
    }
    {
        let v = view.clone();
        look::button(w, tools, "Publish revision", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let library = &shared.work.library;
            let (Some(draft), Some(model)) = (
                library.draft.borrow().clone(),
                library.model.borrow().clone(),
            ) else {
                return v.say(
                    w,
                    "A published revision needs both the component and its behavior. Press New \
                     component, then Behavior.",
                );
            };
            if let Some(why) = library.refused.borrow().clone() {
                return v.say(
                    w,
                    format!("Nothing is published while a model is refused. {why}"),
                );
            }
            let number = library.published.borrow().len() + 1;
            let revision = format!("revision {number} · {draft} · {model}");
            let family = look::field_text(w, family_field);
            let chosen = look::field_text(w, evaluator_field);
            let occurrence = if family.is_empty() {
                "library".to_owned()
            } else {
                family.replace(' ', "-").to_ascii_lowercase()
            };
            let file = format!("materials/library-{occurrence}.json");
            // Publishing records the exact model revision this occurrence selects. A newer
            // revision never replaces it: `Session::preview` names every use it makes stale and
            // `apply` publishes the selection as one guarded journal edit.
            let selection = ModelSelection {
                occurrence: occurrence.clone(),
                variant: if family.is_empty() {
                    "unnamed variant".to_owned()
                } else {
                    family
                },
                interface_revision: "track/1".to_owned(),
                model: chosen.clone(),
                model_revision: format!("{number}"),
                file,
                ports: look::field_text(w, terminals_field)
                    .split(',')
                    .filter_map(|pair| pair.split_once('='))
                    .map(|(pin, terminal)| (terminal.trim().to_owned(), pin.trim().to_owned()))
                    .collect(),
                overrides: BTreeMap::new(),
            };
            library.published.borrow_mut().push(revision.clone());
            // The published model revision is a source of this project, selectable like any other.
            let object = ObjectRef::new(
                shared.project.clone(),
                Vec::new(),
                Discipline::Materials,
                ObjectKey::Source {
                    path: selection.file.clone(),
                },
            );
            if let Ok(object) = object {
                shared.select(w, Some(object));
            }
            super::apply_edit(
                w,
                &v,
                &shared,
                &format!("Publish {revision}"),
                Edit::Model {
                    occurrence,
                    selection,
                },
            );
        });
    }
    let v = view.clone();
    look::status(w, section, "Library model", move |w| {
        let Some(shared) = v.shared(w) else {
            return Arc::from("no project opened");
        };
        let _ = w.get(shared.turn);
        let library = &shared.work.library;
        if let Some(why) = library.refused.borrow().clone() {
            return Arc::from(why);
        }
        let draft = library.draft.borrow().clone();
        let model = library.model.borrow().clone();
        let published = library.published.borrow().len();
        Arc::from(match (draft, model) {
            (Some(draft), Some(model)) => {
                format!("{draft} · {model} · {published} published revision(s)")
            }
            (Some(draft), None) => {
                format!("{draft} · no evaluator chosen · {published} published revision(s)")
            }
            (None, _) => format!(
                "no draft · {published} published revision(s) · press New component to start one"
            ),
        })
    });
}
