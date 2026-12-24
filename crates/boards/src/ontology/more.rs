//! The ontology's remaining forms (B-31, round 3): publishing and packages (O27–O36) on the
//! Vocabularies tab; terminology contexts and wording choices, a distinct meaning, a meaning's
//! uses, the display language (O51, O56, O58, O62, O63) and feature meanings (O64) on the Terms
//! tab. Changes are actions; every inspection is a query whose rows are its result (O72 changed),
//! shown under the form that asked.

use super::{CHOOSE_CONCEPT, CHOOSE_LINGUA, NAME_RULE, O, say};
use crate::kit;
use crate::outbox::Action;
use crate::queries::{BoardQuery, Inspect};
use lince_content::bus::{FieldId, RecordId, SubDemand, SubId, Value};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::world::World;
use std::rc::Rc;
use std::sync::Arc;

/// Characters typed or pasted into the package field (O36); text the component writes may be longer.
pub const PACKAGE_TYPED: usize = 4096;
pub const RESERVED: &str = "Create a named Vocabulary to publish your collection; the private Local home and built-in Lince Vocabulary have reserved identities";
pub const CHOOSE_PUBLISHED: &str = "Choose a published Vocabulary";
/// The features a meaning can stand for (O64), "assignment" first.
pub const FEATURES: [&str; 21] = [
    "assignment",
    "containment",
    "thread",
    "message",
    "reply",
    "reference",
    "call",
    "group",
    "membership",
    "operator",
    "ancestry",
    "agent",
    "actor",
    "person",
    "organ",
    "location",
    "participant",
    "tagging",
    "call session",
    "recording",
    "transcript",
];
/// The fields an inspection's rows carry.
const INSPECT_FIELDS: [&str; 15] = [
    "kind",
    "name",
    "revision",
    "concept_count",
    "source",
    "original_name",
    "definition",
    "body",
    "amount",
    "origin",
    "permanent",
    "head",
    "source_record",
    "concept_id",
    "visibility",
];

/// A text field of an inspection row.
fn t(w: &mut World, r: RecordId, name: &str) -> Arc<str> {
    w.schema
        .id(name)
        .map_or_else(|| Arc::from(""), |f| w.cell(r, f).display())
}

fn flag(w: &mut World, r: RecordId, name: &str) -> bool {
    w.schema
        .id(name)
        .is_some_and(|f| w.cell(r, f) == Value::Bool(true))
}

/// Opens `query` on `sub` (the older one ended), or only ends it.
pub(super) fn ask(w: &mut World, sub: SubId, query: Option<BoardQuery>, fields: &[&str]) {
    crate::threads::unsubscribe(w, sub);
    if let Some(q) = query {
        let ids: Vec<FieldId> = fields.iter().filter_map(|n| w.schema.id(n)).collect();
        w.subscribe(
            sub,
            q.to_query(),
            SubDemand {
                live: true,
                window: 0..u32::MAX,
                fields: ids.into(),
                keys_only: false,
            },
        );
    }
}

/// The rows of `sub`, as Records.
pub(super) fn rows(w: &mut World, sub: SubId) -> Vec<RecordId> {
    let keys = w.sub_keys(sub);
    let recs = w
        .store
        .subs
        .get(&sub)
        .map(|s| s.records.clone())
        .unwrap_or_default();
    keys.into_iter()
        .map(|k| recs.get(&k).copied().unwrap_or(k))
        .collect()
}

/// What an inspection row says, by its kind.
fn line(w: &mut World, r: RecordId) -> Option<String> {
    let kind = t(w, r, "kind");
    Some(match &*kind {
        "publication" => format!(
            "Publication: {} · revision {} · {} Concepts\nSource Organ: {}",
            t(w, r, "name"),
            t(w, r, "revision"),
            t(w, r, "concept_count"),
            t(w, r, "source")
        ),
        "meaning" => {
            let added = t(w, r, "name");
            if added.is_empty() {
                format!("{}: {}", t(w, r, "original_name"), t(w, r, "definition"))
            } else {
                format!(
                    "{} · {added}: {}",
                    t(w, r, "original_name"),
                    t(w, r, "definition")
                )
            }
        }
        "translations" => format!(
            "Translation package: {} meanings · {} missing source meanings\nImporting adds shared terms. Saved definitions and feature meanings keep their selected identities.",
            t(w, r, "concept_count"),
            t(w, r, "amount")
        ),
        "origin" => {
            let more = if flag(w, r, "permanent") {
                " · more uses require a narrower search"
            } else {
                ""
            };
            format!(
                "Origin Organ: {} · {} visible uses{more}",
                t(w, r, "origin"),
                t(w, r, "amount")
            )
        }
        "use" => format!("{} · {}", t(w, r, "head"), t(w, r, "source_record")),
        "context" => {
            let n = t(w, r, "name");
            format!("Context: {}", if n.is_empty() { "General" } else { &n })
        }
        "choice" => format!("{} → {}", t(w, r, "name"), t(w, r, "head")),
        "feature" => format!(
            "{} · revision {} · {} accepted meanings · new controls write {}",
            t(w, r, "name"),
            t(w, r, "revision"),
            t(w, r, "concept_count"),
            t(w, r, "concept_id")
        ),
        "preview" => format!(
            "Reviewed change: {} existing Assertions · {} incompatible · {}",
            t(w, r, "amount"),
            t(w, r, "concept_count"),
            if flag(w, r, "permanent") {
                "can apply"
            } else {
                "cannot apply"
            }
        ),
        _ => return None,
    })
}

/// The result of the inspection on `sub`, under `parent`: its lines, the backend's refusal, or
/// nothing yet.
pub(super) fn result(w: &mut World, parent: NodeIdx, sub: SubId, name: &str) {
    let slot = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(2.0),
        Visual::NONE,
    );
    w.semantics(
        slot,
        Semantics {
            role: Role::Group,
            name: Some(name.into()),
            ..Default::default()
        },
    );
    w.effect(move |w| {
        let rs = rows(w, sub);
        if let Some(reason) = w.store.subs.get(&sub).and_then(|s| s.closed.clone()) {
            kit::label(w, slot, kit::STATUS, kit::DANGER, &reason);
            return;
        }
        for r in rs {
            if let Some(l) = line(w, r) {
                kit::label(w, slot, kit::STATUS, kit::INK, &l);
            }
        }
    });
}

/// Publishing and packages (O27–O36), under the Vocabularies tab's list.
pub(super) fn publishing(w: &mut World, body: NodeIdx, o: &Rc<O>) {
    let (pubs, inspect) = (w.own_sub(), w.own_sub());
    w.on_cleanup(move |w| {
        for s in [pubs, inspect] {
            crate::threads::unsubscribe(w, s);
        }
    });
    let o2 = o.clone();
    w.effect(move |w| {
        let l = w.get(o2.st.lingua);
        w.untrack(|w| {
            ask(
                w,
                pubs,
                l.map(|lingua| BoardQuery::Publications { lingua }),
                &["revision", "visibility"],
            )
        });
    });
    let newest_active = move |w: &mut World| -> Option<RecordId> {
        w.untrack(|w| rows(w, pubs))
            .into_iter()
            .find(|r| &*w.untrack(|w| t(w, *r, "visibility")) == "active")
    };
    let row = crate::ontology::panel_row(w, body);
    let o2 = o.clone();
    kit::button(w, row, "Publish selected", move |w| {
        let Some(l) = w.peek(o2.st.lingua).flatten() else {
            return say(w, &o2, CHOOSE_LINGUA);
        };
        let (permanent, name) = w.untrack(|w| {
            (
                o2.flag(w, l, super::PERMANENT_F),
                o2.text(w, l, super::NAME),
            )
        });
        if permanent || &*name == "Lince" {
            return say(w, &o2, RESERVED);
        }
        o2.outbox.send(w, Action::Publish { lingua: l });
        say(w, &o2, "Saved");
    });
    let o2 = o.clone();
    kit::button(
        w,
        row,
        "Inspect publication",
        move |w| match newest_active(w) {
            Some(p) => ask(
                w,
                inspect,
                Some(BoardQuery::Inspect(Inspect::Publication { publication: p })),
                &INSPECT_FIELDS,
            ),
            None => say(w, &o2, CHOOSE_PUBLISHED),
        },
    );
    let o2 = o.clone();
    kit::button(w, row, "Adopt into Organ", move |w| {
        match newest_active(w) {
            Some(p) => {
                let organ = w.peek(o2.st.organ).flatten();
                o2.outbox.send(
                    w,
                    Action::Adopt {
                        publication: p,
                        organ,
                    },
                );
                say(w, &o2, "Saved");
            }
            None => say(w, &o2, CHOOSE_PUBLISHED),
        }
    });
    let o2 = o.clone();
    kit::button(
        w,
        row,
        "Withdraw publication",
        move |w| match newest_active(w) {
            Some(p) => {
                o2.outbox.send(w, Action::Withdraw { publication: p });
                say(w, &o2, "Saved");
            }
            None => say(w, &o2, CHOOSE_PUBLISHED),
        },
    );
    let field = crate::ontology::field(
        w,
        body,
        "Published package (copy to share or paste to inspect)",
        PACKAGE_TYPED,
    );
    let package = move |w: &World| -> Option<Arc<str>> {
        w.field_text(field)
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .map(Arc::from)
    };
    let acts = crate::ontology::panel_row(w, body);
    let o2 = o.clone();
    kit::button(w, acts, "Inspect pasted package", move |w| {
        match package(w) {
            Some(p) => ask(
                w,
                inspect,
                Some(BoardQuery::Inspect(Inspect::Package { package: p })),
                &INSPECT_FIELDS,
            ),
            None => say(w, &o2, "Invalid Vocabulary package: empty"),
        }
    });
    let o2 = o.clone();
    kit::button(w, acts, "Adopt pasted package", move |w| match package(w) {
        Some(p) => {
            let organ = w.peek(o2.st.organ).flatten();
            o2.outbox
                .send(w, Action::AdoptPackage { package: p, organ });
            say(w, &o2, "Saved");
        }
        None => say(w, &o2, "Invalid Vocabulary package: empty"),
    });
    let o2 = o.clone();
    kit::button(
        w,
        acts,
        kit::tr(kit::Tr::ExportTranslations),
        move |w| match w.peek(o2.st.lingua).flatten() {
            Some(l) => ask(
                w,
                inspect,
                Some(BoardQuery::Inspect(Inspect::Export { lingua: l })),
                &INSPECT_FIELDS,
            ),
            None => say(w, &o2, CHOOSE_LINGUA),
        },
    );
    let o2 = o.clone();
    kit::button(
        w,
        acts,
        kit::tr(kit::Tr::InspectTranslations),
        move |w| match package(w) {
            Some(p) => ask(
                w,
                inspect,
                Some(BoardQuery::Inspect(Inspect::Translations { package: p })),
                &INSPECT_FIELDS,
            ),
            None => say(w, &o2, "Invalid translation package: empty"),
        },
    );
    let o2 = o.clone();
    kit::button(
        w,
        acts,
        kit::tr(kit::Tr::ImportTranslations),
        move |w| match package(w) {
            Some(p) => {
                o2.outbox.send(w, Action::ImportTranslations { package: p });
                say(w, &o2, "Saved");
            }
            None => say(w, &o2, "Invalid translation package: empty"),
        },
    );
    w.effect(move |w| {
        for r in rows(w, inspect) {
            if &*t(w, r, "kind") == "package" {
                let text = t(w, r, "body");
                w.untrack(|w| {
                    if let Some(fs) = w.fields.get_mut(&field) {
                        fs.field.max_chars = fs.field.max_chars.max(text.chars().count());
                    }
                    kit::set_field_text(w, field, &text);
                });
            }
        }
    });
    result(w, body, inspect, "Publication");
    let list = crate::ontology::panel_row(w, body);
    w.semantics(
        list,
        Semantics {
            role: Role::Group,
            name: Some("Publications".into()),
            ..Default::default()
        },
    );
    w.effect(move |w| {
        for p in rows(w, pubs).into_iter().take(30) {
            let withdrawn = &*t(w, p, "visibility") == "withdrawn";
            let label = format!(
                "Inspect publication {}{}",
                t(w, p, "revision"),
                if withdrawn { " · withdrawn" } else { "" }
            );
            kit::button(w, list, &label, move |w| {
                ask(
                    w,
                    inspect,
                    Some(BoardQuery::Inspect(Inspect::Publication { publication: p })),
                    &INSPECT_FIELDS,
                )
            });
        }
    });
}

/// The Terms tab's first rows (O63): "Terminology context" ("General" at first), then "Use
/// context" and "Inspect my choices". Returns the subscription the tab's inspections answer on.
pub(super) fn context(w: &mut World, body: NodeIdx, o: &Rc<O>) -> SubId {
    let inspect = w.own_sub();
    w.on_cleanup(move |w| crate::threads::unsubscribe(w, inspect));
    let context = crate::ontology::field(w, body, "Terminology context", 64);
    w.set_field_text(context, "General");
    let ctx = crate::ontology::panel_row(w, body);
    let o2 = o.clone();
    kit::button(w, ctx, "Use context", move |w| {
        let c = kit::field_text(w, context);
        if c.chars().count() > 64 {
            return say(w, &o2, "Use a context name of at most 64 characters");
        }
        o2.outbox.send(
            w,
            Action::SetContext {
                context: c.as_str().into(),
            },
        );
        say(w, &o2, "Saved");
    });
    kit::button(w, ctx, "Inspect my choices", move |w| {
        ask(
            w,
            inspect,
            Some(BoardQuery::Inspect(Inspect::Terminology)),
            &INSPECT_FIELDS,
        )
    });
    w.effect(move |w| {
        for r in rows(w, inspect) {
            if &*t(w, r, "kind") == "context" {
                let n = t(w, r, "name");
                w.untrack(|w| kit::set_field_text(w, context, &n));
            }
        }
    });
    inspect
}

fn concept(w: &World, o: &O) -> Option<RecordId> {
    w.peek(o.st.concept).flatten()
}

/// "Create meaning" (O56): a distinct source meaning in the chosen Vocabulary.
pub(super) fn create_meaning(
    w: &mut World,
    acts: NodeIdx,
    o: &Rc<O>,
    term: NodeIdx,
    lang: NodeIdx,
    definition: NodeIdx,
) {
    let o2 = o.clone();
    kit::button(w, acts, kit::tr(kit::Tr::CreateMeaning), move |w| {
        let Some(l) = w.peek(o2.st.lingua).flatten() else {
            return say(w, &o2, CHOOSE_LINGUA);
        };
        let (n, lg, d) = (
            kit::field_text(w, term),
            kit::field_text(w, lang).to_lowercase(),
            kit::field_text(w, definition),
        );
        if !super::valid_name(&n) {
            return say(w, &o2, NAME_RULE);
        }
        if d.is_empty() || d.len() > 16_384 {
            return say(w, &o2, "Describe the source meaning in 1–16384 bytes");
        }
        o2.outbox.send(
            w,
            Action::CreateMeaning {
                lingua: l,
                name: n.as_str().into(),
                language: lg.as_str().into(),
                definition: d.as_str().into(),
            },
        );
        say(w, &o2, "Saved");
    });
}

/// "Inspect meaning" (O58): the chosen Concept's meaning and uses, on `inspect`.
pub(super) fn inspect_meaning(w: &mut World, acts: NodeIdx, o: &Rc<O>, inspect: SubId) {
    let o2 = o.clone();
    kit::button(
        w,
        acts,
        kit::tr(kit::Tr::InspectMeaning),
        move |w| match concept(w, &o2) {
            Some(c) => ask(
                w,
                inspect,
                Some(BoardQuery::Inspect(Inspect::Meaning { concept: c })),
                &INSPECT_FIELDS,
            ),
            None => say(w, &o2, CHOOSE_CONCEPT),
        },
    );
}

/// The wording buttons (O51, O62): the display language, the context's and the entered wording,
/// hiding and showing a source term, the original and the automatic wording.
pub(super) fn wording(w: &mut World, acts: NodeIdx, o: &Rc<O>, term: NodeIdx, lang: NodeIdx) {
    let o2 = o.clone();
    kit::button(w, acts, kit::tr(kit::Tr::UseDisplayLanguage), move |w| {
        let lg = kit::field_text(w, lang).to_lowercase();
        if lg.is_empty() {
            return say(w, &o2, "Choose a display language");
        }
        o2.outbox.send(
            w,
            Action::SetLanguage {
                language: lg.as_str().into(),
            },
        );
        say(w, &o2, "Saved");
    });
    let choices = acts;
    let o2 = o.clone();
    kit::button(
        w,
        choices,
        kit::tr(kit::Tr::UseContextWording),
        move |w| match (concept(w, &o2), w.peek(o2.st.term).flatten()) {
            (Some(c), Some(tm)) => {
                o2.outbox.send(
                    w,
                    Action::PreferTerm {
                        concept: c,
                        term: tm,
                    },
                );
                say(w, &o2, "Saved");
            }
            _ => say(w, &o2, "Choose a visible term of this Concept"),
        },
    );
    let o2 = o.clone();
    kit::button(w, choices, kit::tr(kit::Tr::UseEnteredWording), move |w| {
        let Some(c) = concept(w, &o2) else {
            return say(w, &o2, "Choose a Concept with a saved source meaning");
        };
        let n = kit::field_text(w, term);
        if !super::valid_name(&n) {
            return say(w, &o2, NAME_RULE);
        }
        o2.outbox.send(
            w,
            Action::UseWording {
                concept: c,
                wording: n.as_str().into(),
            },
        );
        say(w, &o2, "Saved");
    });
    for (label, hidden) in [
        (kit::tr(kit::Tr::HideSourceTerm), true),
        (kit::tr(kit::Tr::ShowSourceTerm), false),
    ] {
        let o2 = o.clone();
        kit::button(w, choices, label, move |w| {
            match w.peek(o2.st.term).flatten() {
                Some(tm) => {
                    o2.outbox.send(w, Action::HideTerm { term: tm, hidden });
                    say(w, &o2, "Saved");
                }
                None => say(w, &o2, "Choose a shared source term to hide or show"),
            }
        });
    }
    let resets = acts;
    let o2 = o.clone();
    kit::button(
        w,
        resets,
        kit::tr(kit::Tr::OriginalWording),
        move |w| match concept(w, &o2) {
            Some(c) => {
                o2.outbox.send(w, Action::RestoreOriginal { concept: c });
                say(w, &o2, "Saved");
            }
            None => say(w, &o2, CHOOSE_CONCEPT),
        },
    );
    let o2 = o.clone();
    kit::button(
        w,
        resets,
        kit::tr(kit::Tr::AutomaticWording),
        move |w| match concept(w, &o2) {
            Some(c) => {
                o2.outbox.send(w, Action::ResetWording { concept: c });
                say(w, &o2, "Saved");
            }
            None => say(w, &o2, CHOOSE_CONCEPT),
        },
    );
}

/// Feature meanings (O64): a feature's accepted meanings, a reviewed preview of a change and its
/// application.
pub(super) fn features(w: &mut World, body: NodeIdx, o: &Rc<O>) {
    let (inspect, preview) = (w.own_sub(), w.own_sub());
    w.on_cleanup(move |w| {
        for s in [inspect, preview] {
            crate::threads::unsubscribe(w, s);
        }
    });
    let chosen: Signal<Option<&'static str>> = w.signal(None);
    let reviewed: Signal<Option<(bool, bool)>> = w.signal(None);
    kit::label(w, body, kit::SMALL, kit::INK, kit::tr(kit::Tr::FeatureMeanings));
    let row = crate::ontology::panel_row(w, body);
    for f in FEATURES {
        let b = kit::button(w, row, f, move |w| {
            w.set(chosen, Some(f));
            w.set(reviewed, None);
            ask(
                w,
                inspect,
                Some(BoardQuery::Inspect(Inspect::Feature { feature: f.into() })),
                &INSPECT_FIELDS,
            );
            ask(w, preview, None, &[]);
        });
        w.effect(move |w| {
            let on = w.get(chosen) == Some(f);
            w.semantics(
                b,
                Semantics {
                    role: Role::Button,
                    name: Some(f.into()),
                    selected: Some(on),
                    ..Default::default()
                },
            );
        });
    }
    result(w, body, inspect, "Feature");
    let acts = crate::ontology::panel_row(w, body);
    for (label, enabled, write) in [
        ("Preview accepting this meaning", true, false),
        ("Preview writing this meaning", true, true),
        ("Preview removing this meaning", false, false),
    ] {
        let o2 = o.clone();
        kit::button(w, acts, label, move |w| {
            let (Some(f), Some(c)) = (w.peek(chosen).flatten(), w.peek(o2.st.concept).flatten())
            else {
                return say(w, &o2, CHOOSE_CONCEPT);
            };
            w.set(reviewed, Some((enabled, write)));
            ask(
                w,
                preview,
                Some(BoardQuery::Inspect(Inspect::FeaturePreview {
                    feature: f.into(),
                    concept: c,
                    enabled,
                    write,
                })),
                &INSPECT_FIELDS,
            );
        });
    }
    let o2 = o.clone();
    kit::button(w, acts, "Apply reviewed feature change", move |w| {
        let (Some(f), Some(c), Some((enabled, write))) = (
            w.peek(chosen).flatten(),
            w.peek(o2.st.concept).flatten(),
            w.peek(reviewed).flatten(),
        ) else {
            return say(w, &o2, "Preview the change before applying it");
        };
        o2.outbox.send(
            w,
            Action::BindFeature {
                feature: f.into(),
                concept: c,
                enabled,
                write,
            },
        );
        say(w, &o2, "Saved");
    });
    result(w, body, preview, "Reviewed change");
}
