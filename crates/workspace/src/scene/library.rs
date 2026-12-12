//! The Definition library of the Scene document inspector (parity EM65, EM66; EL-64): the
//! definitions another scene publishes are browsed from its folder, one is reviewed with
//! everything it requires — brought in, reused or unavailable, with conflicts kept side by
//! side — and the reviewed set is imported; the document's own definitions are inspected,
//! placed, required by the selected placement and kept local or allowed out.
//!
//! The source scene's folder is asked for through the interface's file picker ("Browse source
//! definitions"): no path is typed. Everything listed is the Program's ([`View`]), by position
//! in its lists; the buttons send an [`Action`]. In the Showoff (`showcase`) "Browse the example
//! parts library" browses the parts library the Program writes for it, as the old inspector did.

use super::{Command, Cx, Sections};
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look::{self, BODY, INK};
use std::collections::BTreeMap;
use std::sync::Arc;

pub const OPEN: &str = "Definition library";
pub const CLOSE: &str = "Close definition library";
pub const BROWSE: &str = "Browse source definitions";
pub const EXAMPLE: &str = "Browse the example parts library";
pub const NO_EXAMPLE: &str = "Open the Showoff workbench.";
pub const SHOW_PINS: &str = "Show source and revision details";
pub const HIDE_PINS: &str = "Hide source and revision details";
pub const IMPORT: &str = "Import reviewed definitions";
pub const LOCAL: &str = "Definitions in this document";
pub const PLACE: &str = "Place this definition";
pub const REQUIRE: &str = "Require for the selected placement";
pub const ALLOW: &str = "Allow this definition to be imported";
pub const KEEP_LOCAL: &str = "Keep this definition local";
pub const INCOMPLETE: &str = "Incomplete import. The destination keeps its current definitions.";

pub const OPENED: &str = "Use a source scene directory to bring in a definition.";
pub const PINS_SHOWN: &str = "Showing source documents and full revisions.";
pub const PINS_HIDDEN: &str = "Showing the dependency summary.";
pub const NO_DESTINATION: &str = "Create or open a destination scene.";
pub const BROWSE_FIRST: &str = "Browse the source first.";
pub const REVIEW: &str = "Review the definitions before importing.";
pub const REVIEW_INCOMPLETE: &str = "Incomplete import. A required definition is unavailable.";
pub const REVIEW_FIRST: &str = "Review a source definition first.";
pub const NO_DEFINITION: &str = "Definition is unavailable.";
pub const INSPECTING: &str = "Inspecting the pinned document definition.";
pub const INSPECT_FIRST: &str = "Inspect a definition first.";
pub const PLACED: &str = "Placed a new occurrence at the local origin.";
pub const SELECT_FIRST: &str = "Select a placement first.";
pub const REQUIRED: &str =
    "The selected placement now pins a local revision with this requirement.";
pub const PERMISSION: &str = "Save the scene to publish the changed import permission.";

/// "Source unavailable. {error}".
pub fn source_unavailable(error: &str) -> String {
    format!("Source unavailable. {error}")
}

/// "Choose a definition to review its requirements. {count} available."
pub fn choose(count: usize) -> String {
    format!("Choose a definition to review its requirements. {count} available.")
}

/// "Imported {count} definitions. Reused {reused}. Existing placements kept their pins."
pub fn imported(count: usize, reused: usize) -> String {
    format!("Imported {count} definitions. Reused {reused}. Existing placements kept their pins.")
}

/// What a placement pins: the document a definition comes from, its identity there and its
/// content's revision.
#[derive(Clone, Debug, PartialEq, Eq)]
#[derive(serde::Serialize)]
pub struct Pin {
    pub document: Arc<str>,
    pub part: Arc<str>,
    pub revision: Arc<str>,
}

impl Pin {
    /// Twelve digits of the revision, after its algorithm's name.
    pub fn short(&self) -> &str {
        self.revision.get(7..19).unwrap_or(&self.revision[..])
    }

    /// The pin in full (shown with "Show source and revision details").
    pub fn reference(&self) -> String {
        format!(
            "Source {}\nDefinition {}\nRevision {}",
            self.document, self.part, self.revision
        )
    }
}

/// What a definition is.
#[derive(Clone, Debug, PartialEq, Eq)]
#[derive(serde::Serialize)]
pub enum Kind {
    Part,
    Material { grade: Arc<str> },
    Unit { symbol: Arc<str> },
}

impl Kind {
    pub fn text(&self) -> String {
        match self {
            Kind::Part => "Part".into(),
            Kind::Material { grade } => format!("Material · grade {grade}"),
            Kind::Unit { symbol } => format!("Unit · {symbol}"),
        }
    }
}

/// A definition listed by name: one the source publishes, or one of this document.
#[derive(Clone, Debug, PartialEq, Eq)]
#[derive(serde::Serialize)]
pub struct Entry {
    pub name: Arc<str>,
    pub pin: Pin,
}

/// What importing would do with one definition of a review.
#[derive(Clone, Debug, PartialEq, Eq)]
#[derive(serde::Serialize)]
pub enum Status {
    BringIn,
    Reuse,
    Unavailable(Arc<str>),
}

/// One definition of a review: the one chosen or one it requires.
#[derive(Clone, Debug, PartialEq, Eq)]
#[derive(serde::Serialize)]
pub struct Item {
    pub pin: Pin,
    /// None for a required definition the source does not name.
    pub name: Option<Arc<str>>,
    pub kind: Option<Kind>,
    pub status: Status,
    /// Definitions of the destination with the same identity and another revision: both stay.
    pub conflicts: Vec<Pin>,
}

/// The source scene browsed.
#[derive(Clone, Debug, PartialEq, Eq)]
#[derive(serde::Serialize)]
pub struct Source {
    pub document: Arc<str>,
    pub revision: Arc<str>,
    /// The definitions it lets out, in its order.
    pub available: Vec<Entry>,
}

/// The review of one source definition.
#[derive(Clone, Debug, PartialEq, Eq)]
#[derive(serde::Serialize)]
pub struct Review {
    pub items: Vec<Item>,
    /// Every definition of it is available.
    pub complete: bool,
    /// It was imported.
    pub applied: bool,
}

/// The document's definition being inspected.
#[derive(Clone, Debug, PartialEq, Eq)]
#[derive(serde::Serialize)]
pub struct Inspected {
    pub name: Arc<str>,
    pub kind: Kind,
    pub pin: Pin,
    /// What it requires: name, kind and pin.
    pub requires: Vec<(Arc<str>, Kind, Pin)>,
    /// The selected placement is of this document, of another definition: it can require this one.
    pub can_require: bool,
    pub local_only: bool,
}

/// What the section shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[derive(serde::Serialize)]
pub struct View {
    pub source: Option<Source>,
    pub review: Option<Review>,
    /// The document's own definitions, in its order.
    pub local: Vec<Entry>,
    pub inspected: Option<Inspected>,
}

/// What the user asked of the section; a definition is named by its place in the list shown.
#[derive(Clone, Debug, PartialEq, Eq)]
#[derive(serde::Serialize,serde::Deserialize,schemars::JsonSchema)]
#[serde(tag="op",content="args",rename_all="kebab-case",deny_unknown_fields)]
pub enum Action {
    /// Ask for the source scene's folder and list what it publishes.
    Browse,
    /// Review the source's definition at this place of [`Source::available`].
    Review(usize),
    Import,
    /// Inspect the document's definition at this place of [`View::local`].
    Inspect(usize),
    Place,
    Require,
    SetLocalOnly(bool),
    /// List what the Showoff's example parts library publishes.
    Example,
}

/// The captions of `entries`, each "{verb} {name} · {short revision}"; two that would read the
/// same get the document, the definition and the full revision added.
pub fn captions(verb: &str, entries: &[Entry]) -> Vec<String> {
    let plain: Vec<String> = entries
        .iter()
        .map(|e| format!("{verb} {} · {}", e.name, e.pin.short()))
        .collect();
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for caption in &plain {
        *counts.entry(caption.as_str()).or_insert(0) += 1;
    }
    plain
        .iter()
        .zip(entries)
        .map(|(caption, e)| {
            if counts[caption.as_str()] > 1 {
                format!(
                    "{caption} · {} · {} · {}",
                    e.pin.document, e.pin.part, e.pin.revision
                )
            } else {
                caption.clone()
            }
        })
        .collect()
}

/// One definition of a review, as its lines (EM65); `pins` adds the pins in full.
pub fn review_line(item: &Item, applied: bool, pins: bool) -> String {
    let status = match &item.status {
        Status::BringIn if applied => "Imported",
        Status::BringIn => "Bring in",
        Status::Reuse => "Reuse",
        Status::Unavailable(_) => "Unavailable",
    };
    let name = item.name.as_deref().unwrap_or("Required definition");
    let mut line = format!("{status} · {name} · {}", item.pin.short());
    if let Some(kind) = &item.kind {
        line.push_str(&format!("\n{}", kind.text()));
    }
    if let Status::Unavailable(reason) = &item.status {
        line.push_str(&format!("\n{reason}"));
    }
    for other in &item.conflicts {
        line.push_str(&format!("\nConflict · keep both · {}", other.short()));
        if pins {
            line.push_str(&format!("\n{}", other.reference()));
        }
    }
    if pins {
        line.push_str(&format!("\n{}", item.pin.reference()));
    }
    line
}

/// The inspected definition, as its lines (EM65).
pub fn inspected_lines(d: &Inspected) -> Vec<String> {
    let mut lines = vec![format!(
        "Document definition · {}\n{}\n{}",
        d.name,
        d.kind.text(),
        d.pin.reference()
    )];
    for (name, kind, pin) in &d.requires {
        lines.push(format!(
            "Requires {name} · {} · {}",
            kind.text(),
            pin.short()
        ));
    }
    lines
}

/// Builds the section under `page`: one button while closed. `showcase`: the Showoff's example
/// library too.
pub fn controls(w: &mut World, page: NodeIdx, cx: &Cx, v: &View, open: Sections, showcase: bool) {
    let st = cx.st;
    let said = cx.clone();
    look::button(w, page, if open.library { CLOSE } else { OPEN }, move |w| {
        let now = !w.peek(st.library).unwrap_or(false);
        w.set(st.library, now);
        said.say(w, OPENED);
    });
    if !open.library {
        return;
    }
    cx.button(w, page, BROWSE, Command::Library(Action::Browse));
    if showcase {
        cx.button(w, page, EXAMPLE, Command::Library(Action::Example));
    }
    if let Some(source) = &v.source {
        for (i, caption) in captions("Review", &source.available).iter().enumerate() {
            cx.button(w, page, caption, Command::Library(Action::Review(i)));
        }
        look::paragraph(
            w,
            page,
            BODY,
            INK,
            &format!(
                "Source catalogue {}\nPublished {}",
                source.document, source.revision
            ),
        );
    }
    if let Some(review) = &v.review {
        for item in &review.items {
            look::paragraph(
                w,
                page,
                BODY,
                INK,
                &review_line(item, review.applied, open.pins),
            );
        }
        if !review.complete {
            look::paragraph(w, page, BODY, INK, INCOMPLETE);
        }
        let said = cx.clone();
        look::button(
            w,
            page,
            if open.pins { HIDE_PINS } else { SHOW_PINS },
            move |w| {
                let now = !w.peek(st.pins).unwrap_or(false);
                w.set(st.pins, now);
                said.say(w, if now { PINS_SHOWN } else { PINS_HIDDEN });
            },
        );
        if review.complete && !review.applied {
            cx.button(w, page, IMPORT, Command::Library(Action::Import));
        }
    }
    look::label(w, page, BODY, INK, LOCAL);
    for (i, caption) in captions("Inspect", &v.local).iter().enumerate() {
        cx.button(w, page, caption, Command::Library(Action::Inspect(i)));
    }
    let Some(d) = &v.inspected else { return };
    for line in inspected_lines(d) {
        look::paragraph(w, page, BODY, INK, &line);
    }
    cx.button(w, page, PLACE, Command::Library(Action::Place));
    if d.can_require {
        cx.button(w, page, REQUIRE, Command::Library(Action::Require));
    }
    cx.button(
        w,
        page,
        if d.local_only { ALLOW } else { KEEP_LOCAL },
        Command::Library(Action::SetLocalOnly(!d.local_only)),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pin(document: &str, revision: &str) -> Pin {
        Pin {
            document: document.into(),
            part: "part_1".into(),
            revision: revision.into(),
        }
    }

    #[test]
    fn a_revision_is_shortened_after_its_algorithm() {
        assert_eq!(
            pin("doc_1", "sha256:0123456789abcdef").short(),
            "0123456789ab"
        );
        assert_eq!(
            pin("doc_1", "short").short(),
            "short",
            "a revision too short is shown whole"
        );
    }

    #[test]
    fn two_entries_that_read_alike_are_told_apart_in_full() {
        let a = Entry {
            name: "Bracket".into(),
            pin: pin("doc_1", "sha256:0123456789abcdef"),
        };
        let b = Entry {
            name: "Bracket".into(),
            pin: pin("doc_2", "sha256:0123456789abcdef"),
        };
        let c = Entry {
            name: "Bolt".into(),
            pin: pin("doc_1", "sha256:fedcba9876543210"),
        };
        let got = captions("Review", &[a, b, c]);
        assert_eq!(
            got[0],
            "Review Bracket · 0123456789ab · doc_1 · part_1 · sha256:0123456789abcdef"
        );
        assert_eq!(
            got[1],
            "Review Bracket · 0123456789ab · doc_2 · part_1 · sha256:0123456789abcdef"
        );
        assert_eq!(got[2], "Review Bolt · fedcba987654");
    }

    #[test]
    fn a_review_line_says_status_kind_reason_and_conflicts() {
        let mut item = Item {
            pin: pin("doc_1", "sha256:0123456789abcdef"),
            name: Some("Steel".into()),
            kind: Some(Kind::Material {
                grade: "S235".into(),
            }),
            status: Status::BringIn,
            conflicts: vec![pin("doc_1", "sha256:fedcba9876543210")],
        };
        assert_eq!(
            review_line(&item, false, false),
            "Bring in · Steel · 0123456789ab\nMaterial · grade S235\nConflict · keep both · fedcba987654"
        );
        assert!(review_line(&item, true, false).starts_with("Imported · Steel"));
        assert!(
            review_line(&item, false, true)
                .ends_with("Source doc_1\nDefinition part_1\nRevision sha256:0123456789abcdef")
        );
        item.status = Status::Unavailable("Kept local by its document.".into());
        item.name = None;
        item.conflicts.clear();
        assert_eq!(
            review_line(&item, false, false),
            "Unavailable · Required definition · 0123456789ab\nMaterial · grade S235\nKept local by its document."
        );
    }
}
