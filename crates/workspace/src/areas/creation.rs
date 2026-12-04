//! An Area's creation defaults for new Records (parity AR100–AR106): the file origin and the
//! Assertions a Record starts with when it is made inside the Area.
//!
//! - **The model** ([`Defaults`]) is part of the Area's [`Spec`], saved with it. An Assertion is
//!   kept as the entry the draft assertion editor gives (`lince_component_hosts::AssertionDraftHandle`:
//!   plain JSON text), which is also what a creation form takes; the Program says each in words
//!   ([`super::Host::assertion_label`]).
//! - **The panel's section** ([`section`]): "File origin for new Records", the saved Assertions
//!   each with "Remove", the draft assertion editor another component builds
//!   (`lince_component_hosts::AssertionDraft`) for the ones to add, "Save creation defaults", and
//!   whether the defaults apply to every Record made in the workspace.
//! - **Applying them** ([`for_form`]): a creation form asks, through the Program
//!   (`lince_component_hosts::CreationDefaults`), for the defaults of the Areas it is in. The Areas
//!   an element is inside are the ones the physics thread reported it entering
//!   ([`super::Areas::inside`]); an Area set to "every new Record in this workspace" counts for
//!   every form of the workspace on show. Areas with different file origins refuse the creation,
//!   in words.

use super::{Areas, Entry};
use lince_component_hosts::AssertionDraftHandle;
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::vocab::ItemId;
use lince_content::world::World;
use lince_controls::look::{self, BODY, INK, MUTED, SMALL};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// The longest file origin, in bytes (the backend's limit).
pub const MAX_ORIGIN: usize = 64;
/// Assertions an Area's defaults hold at most.
pub const MAX_ASSERTIONS: usize = 128;
/// The longest saved Assertion entry, in bytes.
pub const MAX_ENTRY: usize = 20_000;
pub const HEADING: &str = "Record creation";
pub const ORIGIN: &str = "File origin for new Records";
pub const ORIGIN_HELP: &str = "Enter the origin shown in Sync Castle. Use personal for the personal folder, or leave blank to inherit from another Area.";
pub const SAVE: &str = "Save creation defaults";
pub const SAVED: &str = "Creation defaults saved";
pub const REFUSED: &str = "Use a file origin from Sync Castle and valid Assertions";
/// What a creation says when the Areas it is in disagree.
pub const DIFFERENT_ORIGINS: &str = "This Record is inside Areas with different file origins. Move it into one of those Areas to create it.";
pub const NO_EDITOR: &str = "Adding Assertions is not available in this run.";

/// Whether `origin` is a file origin as the backend writes them: a lower-case letter, then
/// lower-case letters, digits and hyphens, at most [`MAX_ORIGIN`] bytes.
pub fn origin_ok(origin: &str) -> bool {
    let mut bytes = origin.bytes();
    origin.len() <= MAX_ORIGIN
        && bytes.next().is_some_and(|b| b.is_ascii_lowercase())
        && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// What a new Record made inside an Area starts with.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Defaults {
    /// The file origin; empty: none (the Record takes another Area's, or the backend's).
    pub origin: Arc<str>,
    /// The Assertions, each an entry of the draft assertion editor.
    pub assertions: Vec<Arc<str>>,
    /// The defaults apply to every Record made in the Area's workspace, wherever its form stands.
    pub everywhere: bool,
}

impl Defaults {
    pub fn is_empty(&self) -> bool {
        self.origin.is_empty() && self.assertions.is_empty()
    }

    pub fn valid(&self) -> bool {
        (self.origin.is_empty() || origin_ok(&self.origin))
            && self.assertions.len() <= MAX_ASSERTIONS
            && self
                .assertions
                .iter()
                .all(|a| !a.trim().is_empty() && a.len() <= MAX_ENTRY)
    }

    /// Adds another Area's defaults to these: its Assertions that are not here yet, and its file
    /// origin, which must be the one already taken.
    pub fn merge(&mut self, other: &Defaults) -> Result<(), &'static str> {
        if !other.origin.is_empty() {
            if self.origin.is_empty() {
                self.origin = other.origin.clone();
            } else if self.origin != other.origin {
                return Err(DIFFERENT_ORIGINS);
            }
        }
        for a in &other.assertions {
            if !self.assertions.contains(a) {
                self.assertions.push(a.clone());
            }
        }
        Ok(())
    }

    /// The defaults in one line, for the Area's behaviour summary; empty when there are none.
    pub fn describe(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if !self.origin.is_empty() {
            parts.push(format!("file origin {}", self.origin));
        }
        match self.assertions.len() {
            0 => {}
            1 => parts.push("1 Assertion".to_string()),
            n => parts.push(format!("{n} Assertions")),
        }
        if !parts.is_empty() && self.everywhere {
            parts.push("every new Record here".to_string());
        }
        parts.join(", ")
    }
}

/// The creation defaults of the Areas element `form` is in: every Area that is on and has
/// defaults, in the order the Areas came, when the physics thread reported `form` inside it or
/// when it is set to every new Record of the workspace on show.
pub fn for_form(w: &mut World, areas: &Areas, form: ItemId) -> Result<Defaults, &'static str> {
    let inside = areas.inside(form);
    let shown = areas.shown();
    let mut out = Defaults::default();
    for e in areas.all() {
        let Some(spec) = w.peek(e.spec) else { continue };
        if !spec.enabled || spec.creation.is_empty() {
            continue;
        }
        let here = spec.creation.everywhere && e.workspace == shown;
        if here || w.area_id(e.item, 0).is_some_and(|a| inside.contains(&a)) {
            out.merge(&spec.creation)?;
        }
    }
    Ok(out)
}

/// The body of the "Record creation" section of the Area of `e` (what its new Records start
/// with), under `parent` (the Areas tab's collapsible section).
pub fn section(w: &mut World, parent: NodeIdx, areas: &Rc<Areas>, e: &Entry) {
    look::paragraph(
        w,
        parent,
        SMALL,
        MUTED,
        "A Record made by a form inside this Area starts with these: its file origin and its Assertions.",
    );
    let (item, spec) = (e.item, e.spec);
    look::label(w, parent, SMALL, MUTED, ORIGIN);
    let start = w
        .peek(spec)
        .map(|s| s.creation.origin.to_string())
        .unwrap_or_default();
    let origin = look::input(
        w,
        parent,
        LayoutStyle::default().w(Sizing::Fill(1.0)).pad(4.0),
        ORIGIN,
        &start,
        MAX_ORIGIN,
    );
    look::tip(w, origin, ORIGIN_HELP, false);
    look::label(w, parent, SMALL, MUTED, "Assertions of new Records");
    let saved = look::column(w, parent, 2.0);
    let a = areas.clone();
    look::keyed(
        w,
        saved,
        move |w| w.with(spec, |s| s.creation.assertions.clone()),
        move |w, list, entry: &Arc<str>| {
            let row = look::row(w, list, 8.0);
            let words = a.assertion_label(entry);
            look::label(w, row, BODY, INK, &words);
            let (a, entry) = (a.clone(), entry.clone());
            let b = look::button(w, row, "Remove", move |w| {
                a.edit(w, item, |s| s.creation.assertions.retain(|x| *x != entry));
            });
            w.semantics(
                b,
                lince_content::rows::Semantics {
                    role: lince_content::rows::Role::Button,
                    name: Some(format!("Remove {words}").into()),
                    ..Default::default()
                },
            );
            row
        },
    );
    look::status(w, parent, "Creation Assertions count", move |w| {
        w.with(spec, |s| match s.creation.assertions.len() {
            0 => Arc::from("No Assertions yet."),
            1 => Arc::from("1 Assertion."),
            n => Arc::from(format!("{n} Assertions.")),
        })
    });
    let draft: Rc<RefCell<Option<Rc<dyn AssertionDraftHandle>>>> = Rc::default();
    match w.ext::<lince_component_hosts::AssertionDraft>() {
        Some(editor) => {
            let holder = look::column(w, parent, 4.0);
            *draft.borrow_mut() = Some((editor.0)(w, holder));
        }
        None => {
            look::label(w, parent, SMALL, MUTED, NO_EDITOR);
        }
    }
    let said = w.signal(Arc::<str>::from(""));
    let a = areas.clone();
    look::button(w, parent, SAVE, move |w| {
        let text = look::field_text(w, origin);
        let handle = draft.borrow().clone();
        let added = match &handle {
            Some(h) => match h.take_json(w) {
                Ok(entries) => entries,
                Err(reason) => {
                    w.set(said, reason);
                    return;
                }
            },
            None => Vec::new(),
        };
        let mut taken = false;
        let valid = a.edit(w, item, |s| {
            let mut next = s.creation.clone();
            next.origin = Arc::from(text.as_str());
            for entry in &added {
                if !next.assertions.iter().any(|x| **x == **entry) {
                    next.assertions.push(Arc::from(entry.as_str()));
                }
            }
            if next.valid() {
                s.creation = next;
                taken = true;
            }
        });
        if taken && valid {
            if let Some(h) = &handle {
                h.clear(w);
            }
            w.set(said, Arc::from(SAVED));
        } else {
            w.set(said, Arc::from(REFUSED));
        }
    });
    look::status(w, parent, "Creation defaults status", move |w| w.get(said));
    let a = areas.clone();
    look::toggle(
        w,
        parent,
        move |w| {
            Arc::from(if w.with(spec, |s| s.creation.everywhere) {
                "Every new Record in this workspace: On"
            } else {
                "Every new Record in this workspace: Off"
            })
        },
        move |w| {
            a.edit(w, item, |s| s.creation.everywhere = !s.creation.everywhere);
        },
    );
    look::paragraph(
        w,
        parent,
        SMALL,
        MUTED,
        "On: every Record made with a form in this workspace starts with these defaults, wherever the form stands. Off: only a form the physics places inside the Area.",
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn defaults(origin: &str, assertions: &[&str]) -> Defaults {
        Defaults {
            origin: Arc::from(origin),
            assertions: assertions.iter().map(|a| Arc::from(*a)).collect(),
            everywhere: false,
        }
    }

    #[test]
    fn ar_a_file_origin_is_lower_case_letters_digits_and_hyphens() {
        assert!(origin_ok("personal") && origin_ok("folder-42"));
        assert!(
            !origin_ok("")
                && !origin_ok("42-folder")
                && !origin_ok("Personal")
                && !origin_ok("a b")
        );
        assert!(!origin_ok(&"a".repeat(65)));
        assert!(defaults("", &[]).valid() && defaults("", &[]).is_empty());
        assert!(!defaults("No", &[]).valid());
        assert!(!defaults("", &[" "]).valid());
    }

    #[test]
    fn ar_defaults_of_overlapping_areas_join_and_different_origins_refuse() {
        let mut d = defaults("", &["{\"concept\":\"todo\"}"]);
        assert_eq!(
            d.merge(&defaults(
                "personal",
                &["{\"concept\":\"todo\"}", "{\"concept\":\"next\"}"]
            )),
            Ok(())
        );
        assert_eq!(
            d,
            defaults(
                "personal",
                &["{\"concept\":\"todo\"}", "{\"concept\":\"next\"}"]
            )
        );
        assert_eq!(d.merge(&defaults("personal", &[])), Ok(()));
        assert_eq!(d.merge(&defaults("shared", &[])), Err(DIFFERENT_ORIGINS));
        assert_eq!(d.describe(), "file origin personal, 2 Assertions");
        d.everywhere = true;
        assert_eq!(
            d.describe(),
            "file origin personal, 2 Assertions, every new Record here"
        );
        assert_eq!(Defaults::default().describe(), "");
    }
}
