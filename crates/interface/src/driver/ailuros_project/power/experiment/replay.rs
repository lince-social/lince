//! The loop is a separate electrical sub-study. It can be used to
//! commission the inputs before every assembly solver is attached.
use super::super::super::studies::{Key, export, jobs};
use super::{Castle, Fields, Recipe, Session, revision};
use lince_ailuros_project::coupled::replay::{self, Report};
use lince_content::{reactive::RtExt, rows::NodeIdx, world::World};
use lince_controls::look;
use std::{rc::Rc, sync::Arc};

fn prepare(w: &World, s: &Session, f: Fields, key: Key) -> Result<jobs::Job, String> {
    let recipe = Recipe::read(s, &key.id)?;
    if recipe.source != f.source(w, s)? {
        return Err("Save coupled input to include the edited source in the replay.".into());
    }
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
    let text = w.signal(Arc::<str>::from(
        "Save coupled input before starting a native replay.",
    ));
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
                let report = key.result::<Report>(&shared.session.borrow())?.data;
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
                        w.set(text, Arc::from(slice.join("\n")));
                    }
                    _ => {
                        w.set(text, Arc::from(report.summary));
                    }
                }
                Ok(())
            })();
            if let Err(e) = result {
                v.say(w, e.clone());
                w.set(text, Arc::from(e));
            }
        });
    }
    look::status(w, section, "Electrical replay report", move |w| w.get(text));
}
