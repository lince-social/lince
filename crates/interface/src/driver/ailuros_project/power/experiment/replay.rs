//! The loop is a separate electrical sub-study. It can be used to
//! commission the inputs before every assembly solver is attached.
use super::super::super::studies::{Inputs, Key, export, jobs};
use super::{Castle, Fields, Recipe, Session, revision};
use lince_ailuros_project::coupled::replay::{self, Report};
use lince_ailuros_project::study::portable::Attempt;
use lince_content::{reactive::RtExt, rows::NodeIdx, world::World};
use lince_controls::look;
use std::{rc::Rc, sync::Arc};

// Keep the visible report tied to the exact recipe, optional recording
// and generated field. Selecting an unrelated object changes none of them.
#[derive(Clone, PartialEq, Eq)]
struct Displayed {
    attachment: u64,
    fields: [Arc<str>; 3],
    key: Key,
    sources: Inputs,
    body: Arc<str>,
}

fn entered(w: &mut World, fields: Fields) -> [Arc<str>; 3] {
    [fields.id, fields.values, fields.recording]
        .map(|n| w.field_value(n).map(|v| v.0).unwrap_or_default())
}

fn saved(w: &World, s: &Session, f: Fields, key: &Key) -> Result<Recipe, String> {
    if s.bytes_of(&key.path()).is_none() {
        return Err("Save coupled input before starting a native replay.".into());
    }
    let recipe = Recipe::read(s, &key.id)?;
    // A run parses the retained CSV once below. A result checks the
    // retained member digest through Key::result without decoding it.
    if recipe.source != f.stimulus(w)? {
        return Err("Save coupled input to include the edited source in the replay.".into());
    }
    Ok(recipe)
}

fn prepare(w: &World, s: &Session, f: Fields, key: Key) -> Result<jobs::Job, String> {
    let recipe = saved(w, s, f, &key)?;
    let trace = recipe.source.input(s)?;
    let revision = revision(s);
    let inputs = key.inputs(s, recipe.source.recording)?;
    Ok(Box::new(move || {
        let report = replay::run(trace, &revision.0)?;
        key.produce(inputs, "native-electrical/1", report, vec![])
    }))
}

pub(super) fn controls(w: &mut World, section: NodeIdx, view: &Rc<Castle>, fields: Fields) {
    look::paragraph(
        w,
        section,
        look::SMALL,
        look::MUTED,
        "Electrical replay uses the saved supply and loop only. The pulse probe runs on the same clock. Export writes CSV, VCD and JSON in a chosen folder.",
    );
    let text = w.signal(Err::<Displayed, Arc<str>>(Arc::from(
        "Save coupled input before starting a native replay.",
    )));
    let row = look::wrap_row(w, section);
    let at = super::field(w, row, "First input", "1", 90.);
    for action in [
        "Replay electrical load",
        "Show energy balance",
        "Show ordered inputs",
        "Export coupled traces",
    ] {
        let v = view.clone();
        look::button(w, row, action, move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open an experiment first.");
            };
            let result = (|| -> Result<(), String> {
                let key = Key::new("coupled", &fields.id(w))?;
                if action == "Replay electrical load" {
                    let job = prepare(w, &shared.session.borrow(), fields, key)?;
                    jobs::submit(w, &v, &shared, "Electrical replay", 30_000, job);
                    return Ok(());
                }
                saved(w, &shared.session.borrow(), fields, &key)?;
                let field = key.result::<Report>(&shared.session.borrow())?;
                let mut sources = field.inputs;
                sources.add(&shared.session.borrow(), &key.output())?;
                let report = field.data;
                let display = |w: &mut World, body: String| {
                    let report = Displayed {
                        attachment: w.get(v.attached),
                        fields: entered(w, fields),
                        key: key.clone(),
                        sources,
                        body: Arc::from(body),
                    };
                    w.set(text, Ok(report));
                };
                match action {
                    "Export coupled traces" => export::request(
                        w,
                        &v,
                        &key.id,
                        vec![
                            ("csv", report.csv),
                            ("vcd", report.vcd),
                            ("json", report.metadata),
                        ],
                    ),
                    "Show ordered inputs" => {
                        let start = look::field_text(w, at)
                            .trim()
                            .parse::<usize>()
                            .map_err(|_| "Enter a positive first input number.")?;
                        if !(1..=report.journal.len()).contains(&start) {
                            return Err(format!(
                                "Choose an input between 1 and {}.",
                                report.journal.len()
                            ));
                        }
                        let slice = report
                            .journal
                            .iter()
                            .enumerate()
                            .skip(start - 1)
                            .take(16)
                            .map(|(i, s)| format!("{} · {s}", i + 1))
                            .collect::<Vec<_>>();
                        display(w, slice.join("\n"));
                    }
                    _ => {
                        display(w, report.summary);
                    }
                }
                Ok(())
            })();
            if let Err(e) = result {
                v.say(w, e.clone());
                w.set(text, Err(Arc::from(e)));
            }
        });
    }
    let v = view.clone();
    look::status(w, section, "Electrical replay report", move |w| {
        let Some(shared) = v.shared(w) else {
            return Arc::from("Open an experiment first.");
        };
        let shown = match w.get(text) {
            Ok(shown) => shown,
            Err(why) => return why,
        };
        if shown.attachment != w.get(v.attached) || shown.fields != entered(w, fields) {
            return Arc::from("Replay inputs changed. Request the matching result.");
        }
        let _ = w.get(shared.turn);
        let s = shared.session.borrow();
        if Attempt::check(&s, &shown.key.kind, &shown.key.id).is_err()
            || shown.sources.ensure(&s).is_err()
        {
            return Arc::from("Replay result changed. Check the saved inputs and run again.");
        }
        shown.body
    });
}
