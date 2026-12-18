//! **Convert schema 1 design** (01): an old schema 1 `.json` design previewed as a KiCad project,
//! answered, then accepted into a project that has no KiCad project yet.
//!
//! - **Picked through a read grant.** The builder picks the `.json`; its bytes arrive through the
//!   grant, and the KiCad project's name is the file's stem.
//! - **Previewed, never filled.** `Session::preview_schema1` writes nothing. `Schema 1 conversion`
//!   shows the counts read back (placements, terminals, nets), every pin-to-pad mapping as `REF
//!   label: pin X → pad Y`, what the conversion drew itself and what it does not carry. Each
//!   question the original cannot answer, such as a part's real value, gets a field of its own.
//! - **Answered, then previewed again.** `Preview conversion` reads every question's field and
//!   previews again with the answers.
//! - **Accepted as one edit.** `Accept conversion` calls `Session::accept_schema1`, which previews
//!   again from the original and refuses while any question is unanswered, then applies the
//!   batch. A refusal is shown as the session words it.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros_project::schema1::Conversion;
use lince_ailuros_project::session::Session;
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::look;

use super::{Ask, Castle, Shared, caption, pick, project};

/// The largest schema 1 design read through a grant.
const MAX_DESIGN: u64 = 4 * 1024 * 1024;

/// A design being converted: its name, its original bytes, the answers so far and the last
/// preview, or its refusal verbatim.
pub(crate) struct Converting {
    name: String,
    original: Vec<u8>,
    answers: BTreeMap<String, String>,
    previewed: Result<Conversion, String>,
}

/// The command, the status, one field per question, `Preview conversion` and `Accept conversion`.
pub(crate) fn controls(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    let row = look::wrap_row(w, section);
    {
        let v = view.clone();
        look::button(w, row, "Convert schema 1 design…", move |w| {
            if v.shared(w).is_none() {
                return v.say(w, "Start a project with no KiCad project, then convert into it.");
            }
            v.say(w, "Choose the schema 1 design (.json) to convert.");
            pick(w, v.item, Ask::Schema1);
        });
    }
    // The fields of the questions shown now, by reference.
    let fields: Rc<RefCell<BTreeMap<String, NodeIdx>>> = Rc::default();
    {
        let (v, fields) = (view.clone(), fields.clone());
        look::button(w, row, "Preview conversion", move |w| {
            let Some(shared) = v.shared(w) else { return };
            let typed: Vec<(String, String)> = fields
                .borrow()
                .iter()
                .map(|(reference, f)| (reference.clone(), look::field_text(w, *f)))
                .filter(|(_, value)| !value.is_empty())
                .collect();
            let said = repreview(&shared, typed);
            shared.changed(w);
            v.say(w, said);
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Accept conversion", move |w| {
            let Some(shared) = v.shared(w) else { return };
            let said = accept(&shared);
            shared.changed(w);
            v.say(w, said);
        });
    }
    let v = view.clone();
    look::status(w, section, "Schema 1 conversion", move |w| {
        let Some(shared) = v.shared(w) else {
            return Arc::from("no project opened");
        };
        let _ = w.get(shared.turn);
        Arc::from(match shared.converting.borrow().as_ref() {
            None => "no schema 1 design chosen".to_owned(),
            Some(c) => match &c.previewed {
                Ok(conversion) => described(conversion),
                Err(why) => format!("{} not converted: {why}", c.name),
            },
        })
    });
    let host = look::column(w, section, 2.);
    let keys = view.clone();
    look::keyed(
        w,
        host,
        move |w| {
            let Some(shared) = keys.shared(w) else {
                return Vec::new();
            };
            let _ = w.get(shared.turn);
            let held = shared.converting.borrow();
            let asked: Vec<(String, String)> = held
                .iter()
                .filter_map(|c| c.previewed.as_ref().ok())
                .flat_map(|c| c.questions.iter().map(|q| (q.reference.clone(), q.asks.clone())))
                .collect();
            asked
        },
        move |w, parent, (reference, asks): &(String, String)| {
            let column = look::column(w, parent, 2.);
            caption(w, column, asks);
            let f = look::input(
                w,
                column,
                LayoutStyle::default().w(Sizing::Fixed(200.)),
                &format!("Schema 1 value {reference}"),
                "",
                128,
            );
            fields.borrow_mut().insert(reference.clone(), f);
            column
        },
    );
}

/// A read grant arrived for `Convert schema 1 design…`: the bytes are fetched, then previewed.
pub(crate) fn granted(w: &mut World, view: &Rc<Castle>, source: &str, name: &str) {
    let Some(stem) = name.strip_suffix(".json").filter(|s| !s.is_empty()) else {
        return view.say(w, format!("{name} is not a schema 1 design: choose its .json file."));
    };
    view.say(w, format!("Reading {name} through its grant…"));
    let (item, stem) = (view.item, stem.to_owned());
    let id = w.fetch(source, MAX_DESIGN);
    let root = w.rt.root();
    let done = Cell::new(false);
    w.within(root, move |w| {
        w.effect(move |w| {
            if done.get() {
                return;
            }
            let Some(got) = w.fetched(id) else { return };
            done.set(true);
            let stem = stem.clone();
            w.untrack(move |w| {
                let Some(view) = super::view_of(w, item) else { return };
                let Some(shared) = view.shared(w) else {
                    return view.say(w, "The project closed before the design arrived.");
                };
                let said = match got {
                    Ok(bytes) => start(&shared, &stem, bytes.to_vec()),
                    Err(why) => format!("{stem}.json could not be read: {why}"),
                };
                shared.changed(w);
                view.say(w, said);
            });
        });
    });
}

/// The first preview of `original` as the KiCad project `name`, with no answer yet.
fn start(shared: &Shared, name: &str, original: Vec<u8>) -> String {
    let previewed = preview(&shared.session.borrow(), name, &original, &BTreeMap::new());
    let said = said(name, &previewed);
    *shared.converting.borrow_mut() = Some(Converting {
        name: name.to_owned(),
        original,
        answers: BTreeMap::new(),
        previewed,
    });
    said
}

/// `Preview conversion`: the typed answers join the earlier ones, and the design is previewed again.
pub(crate) fn repreview(shared: &Shared, typed: Vec<(String, String)>) -> String {
    let mut held = shared.converting.borrow_mut();
    let Some(c) = held.as_mut() else {
        return "Choose a schema 1 design first: press Convert schema 1 design….".to_owned();
    };
    c.answers.extend(typed);
    c.previewed = preview(&shared.session.borrow(), &c.name, &c.original, &c.answers);
    said(&c.name, &c.previewed)
}

/// `Accept conversion`: accepted from a fresh preview and applied as one edit, or the refusal.
pub(crate) fn accept(shared: &Shared) -> String {
    let conversion = match shared.converting.borrow().as_ref().map(|c| c.previewed.clone()) {
        None => return "Choose a schema 1 design first: press Convert schema 1 design….".to_owned(),
        Some(Err(why)) => return format!("Not accepted: {why}"),
        Some(Ok(conversion)) => conversion,
    };
    let preview = shared.session.borrow().accept_schema1(&conversion);
    let applied = preview.and_then(|p| shared.session.borrow_mut().apply(p));
    match applied {
        Ok(applied) => {
            *shared.work.contents.borrow_mut() = project::staged_contents(&shared.session.borrow());
            *shared.converting.borrow_mut() = None;
            format!(
                "Converted {} into electronics/{}.kicad_pro · applied as one edit at generation {} · \
                 the original kept as electronics/schema1/{}.json",
                conversion.name, conversion.name, applied.generation.0, conversion.name
            )
        }
        Err(e) => format!("Not accepted: {e}"),
    }
}

fn preview(
    session: &Session,
    name: &str,
    original: &[u8],
    answers: &BTreeMap<String, String>,
) -> Result<Conversion, String> {
    session
        .preview_schema1(name, original, answers)
        .map_err(|e| e.to_string())
}

fn said(name: &str, previewed: &Result<Conversion, String>) -> String {
    match previewed {
        Ok(c) if c.questions.is_empty() => {
            format!("Previewed {name}: every question answered; press Accept conversion.")
        }
        Ok(c) => format!(
            "Previewed {name}: {} question(s) to answer before it can be accepted.",
            c.questions.len()
        ),
        Err(why) => format!("{name} not converted: {why}"),
    }
}

/// The preview as `Schema 1 conversion` shows it: counts, mappings, questions, drawn and not
/// converted, one line each.
pub(crate) fn described(c: &Conversion) -> String {
    let join = |items: Vec<String>| {
        if items.is_empty() {
            "none".to_owned()
        } else {
            items.join(" · ")
        }
    };
    let mappings = c
        .mappings
        .iter()
        .map(|m| format!("{} {}: pin {} → pad {}", m.reference, m.label, m.schema1_pin, m.pad))
        .collect();
    let questions = c
        .questions
        .iter()
        .map(|q| format!("{}: {}", q.reference, q.asks))
        .collect();
    format!(
        "{}: {} placement(s), {} terminal(s), {} net(s)\nmappings: {}\nquestions: {}\ndrawn: {}\nnot \
         converted: {}",
        c.name,
        c.placements,
        c.terminals,
        c.nets,
        join(mappings),
        join(questions),
        join(c.drawn.clone()),
        join(c.not_converted.clone())
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_ailuros_project::session::Seed;

    const B43: &[u8] = include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../ecad/tests/fixtures/b43.json"
    ));

    /// 01 line 45 on B43: six questions, the counts and every mapping shown; acceptance refused
    /// until every value is answered, then applied as one edit.
    #[test]
    fn b43_asks_six_values_is_refused_until_answered_then_accepted() {
        let (mut session, _) = Session::new_project("Head", Seed::Protoboard).expect("a project");
        let first = preview(&session, "b43", B43, &BTreeMap::new()).expect("B43 previews");
        assert_eq!(first.questions.len(), 6, "{:?}", first.questions);
        let text = described(&first);
        assert!(text.starts_with("b43: 6 placement(s), 12 terminal(s), 5 net(s)\n"), "{text}");
        assert!(text.contains(": pin ") && text.contains(" → pad "), "{text}");

        let refused = session.accept_schema1(&first).expect_err("unanswered");
        assert!(refused.to_string().contains("still asks"), "{refused}");

        let answers: BTreeMap<String, String> = first
            .questions
            .iter()
            .map(|q| (q.reference.clone(), format!("value of {}", q.reference)))
            .collect();
        let answered = preview(&session, "b43", B43, &answers).expect("answered");
        assert!(answered.questions.is_empty());
        assert!(described(&answered).contains("\nquestions: none\n"));
        let accepted = session.accept_schema1(&answered).expect("accepted");
        session.apply(accepted).expect("applied");
        assert!(session.bytes_of("electronics/b43.kicad_pro").is_some());
        assert_eq!(
            session.bytes_of("electronics/schema1/b43.json"),
            Some(B43),
            "the original is kept"
        );
    }
}
