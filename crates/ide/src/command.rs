use crate::lingua::Assist;
use crate::runs::{IdeRun, LinguaReport, MAX_TOOL_BYTES};
use lince_components::editor::{self, Doc, DocStore, Syntax};
use lince_content::bus::RecordId;
use lince_content::reactive::{Host, RtExt};
use lince_content::rows::{NodeIdx, NodeKind};
use lince_content::runs::RunState;
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::text::keys::keysym;
use lince_content::vocab::ItemId;
use lince_content::vocab::Mods;
use lince_content::world::World;
use lince_controls::look::{self, MUTED, SMALL};
use lince_files::command::{language_settings, select_language};
use lince_files::runs::CommandLanguage;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
};

type RawEditor = dyn Fn(&mut World, NodeIdx);

pub fn tools(
    w: &mut World,
    parent: NodeIdx,
    record: RecordId,
    docs: &Rc<DocStore>,
    height: f32,
    raw: Rc<RawEditor>,
) {
    let Some(field) = w.schema.id("body") else {
        return raw(w, parent);
    };
    let state = language_settings(w, record);
    let code = w.signal(false);
    let row = look::wrap_row(w, parent);
    w.effect(move |w| match w.get(state) {
        Ok(Some(current)) => {
            if current.managed {
                look::label(
                    w,
                    row,
                    SMALL,
                    MUTED,
                    &format!("{} · synced script", current.language.name()),
                );
            } else {
                for choice in [CommandLanguage::Bash, CommandLanguage::Lingua] {
                    let b = look::button(w, row, choice.name(), move |w| {
                        if choice != current.language {
                            select_language(w, record, state, Some(choice));
                        }
                    });
                    look::set_button_selected(w, b, current.language == choice);
                }
            }
            look::toggle(
                w,
                row,
                move |w| {
                    if w.get(code) {
                        "Plain editor".into()
                    } else {
                        "Code editor".into()
                    }
                },
                move |w| {
                    let on = w.peek(code).unwrap_or(false);
                    w.set(code, !on);
                },
            );
        }
        Ok(None) => {
            look::label(w, row, SMALL, MUTED, "Reading language…");
        }
        Err(why) => {
            look::label(w, row, SMALL, MUTED, &why);
            look::button(w, row, "Retry", move |w| {
                select_language(w, record, state, None)
            });
        }
    });
    let item = w.rows.item[parent as usize];
    let docs = docs.clone();
    let slot = look::column(w, parent, 4.0);
    w.effect(move |w| {
        let active = w.get(code).then(|| w.get(state).ok().flatten()).flatten();
        w.untrack(|w| {
            let Some(current) = active else {
                return raw(w, slot);
            };
            let syntax = match current.language {
                CommandLanguage::Bash => Syntax::Hash,
                CommandLanguage::Lingua => Syntax::Lingua,
            };
            let doc = docs.body(w, record, field, syntax);
            let bar = (syntax == Syntax::Lingua).then(|| look::wrap_row(w, slot));
            let host = w.node(
                slot,
                NodeKind::Box,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fixed(height))
                    .clip(),
                Visual::NONE,
            );
            editor::editor(doc.clone(), w.mono_face, 14.0)(w, item, host);
            let view = doc.borrow().view_node(item);
            if let Some(view) = view {
                w.code_gutter(view, 44.0);
                if let Some(bar) = bar {
                    toolbar(w, bar, view, item, &doc);
                }
            }
        });
    });
}

pub(crate) fn apply(
    w: &mut World,
    doc: &Rc<RefCell<Doc>>,
    item: ItemId,
    report: &LinguaReport,
) -> String {
    if let Some((line, reason)) = &report.issue {
        editor::mark_lines(w, doc, vec![(*line, reason.clone())]);
        return format!("Line {} · {reason}", line + 1);
    }
    editor::mark_lines(w, doc, Vec::new());
    if let Some(formatted) = &report.formatted {
        let original = doc.borrow().text();
        let (at, deleted, inserted) = lince_content::text::session::diff(&original, formatted);
        let start = original[..at].chars().count();
        let end = start + original[at..at + deleted].chars().count();
        editor::replace(w, doc, item, start..end, inserted);
        if doc.borrow().rope != formatted.as_ref() {
            return "The text changed or the result exceeds the editor limit. Formatting skipped."
                .into();
        }
        return "Formatted · Undo restores the previous text".into();
    }
    "Lingua check passed".into()
}

fn toolbar(w: &mut World, bar: NodeIdx, view: NodeIdx, item: ItemId, doc: &Rc<RefCell<Doc>>) {
    let message = w.signal(Arc::<str>::from(""));
    let suggestions = crate::lang::Suggestions::new(w);
    let options = suggestions.offer;
    let assist = Assist {
        doc: doc.clone(),
        item,
        file: None,
        suggestions: suggestions.clone(),
        message,
    };
    assist.attach(w, |_| true);
    let keys = assist.clone();
    let handler = w.rows.handlers.entry(view).or_default();
    let previous = handler.key_mods.take();
    handler.key_mods = Some(Rc::new(move |w, node, ks, mods: Mods, repeat| {
        if mods.0 == Mods::CTRL && ks == keysym::SPACE {
            if !repeat {
                keys.complete(w, true);
            }
        } else if ks != keysym::ESCAPE || !keys.suggestions.dismiss(w) {
            return previous
                .as_ref()
                .is_some_and(|f| f(w, node, ks, mods, repeat));
        }
        true
    }));
    let pulse = editor::pulse(w, doc);
    let revision = Rc::new(Cell::new(doc.borrow().revision));
    let previous = revision.clone();
    let current = doc.clone();
    w.effect(move |w| {
        w.get(pulse);
        let now = current.borrow().revision;
        if previous.replace(now) != now {
            w.set(message, Arc::from(""));
        }
    });
    for (caption, format) in [("Check", false), ("Format", true)] {
        let doc = doc.clone();
        let reported = revision.clone();
        look::button(w, bar, caption, move |w| {
            if doc.borrow().rope.len_bytes() > MAX_TOOL_BYTES {
                w.set(message, Arc::from("Script exceeds the language tool limit"));
                return;
            }
            let revision = doc.borrow().revision;
            let text = doc.borrow().text().into();
            let spec = IdeRun::Lingua {
                text,
                format,
                file: false,
            }
            .spec();
            let id = w.run(Some(item), None, &spec);
            let doc = doc.clone();
            let reported = reported.clone();
            w.on_run_end(id, move |w, state| {
                if w.rt_ref().signal_alive(message.id) && doc.borrow().revision == revision {
                    let answer = match state {
                        RunState::Failed(why) => why.clone(),
                        _ => state
                            .reply()
                            .and_then(|r| r.get::<LinguaReport>())
                            .map(|report| Arc::from(apply(w, &doc, item, report)))
                            .unwrap_or_else(|| Arc::from("Check interrupted")),
                    };
                    reported.set(doc.borrow().revision);
                    w.set(message, answer);
                }
                w.forget_run(id);
            });
        });
    }
    look::button(w, bar, "Complete", move |w| assist.complete(w, true));
    look::value_label(
        w,
        bar,
        LayoutStyle::default(),
        SMALL,
        MUTED,
        "Language feedback",
        move |w| w.get(message),
    );
    let current = doc.clone();
    w.effect(move |w| {
        let Some(offer) = w.get(options) else {
            return;
        };
        let cancel = suggestions.clone();
        look::button(w, bar, "Cancel completion", move |w| {
            cancel.dismiss(w);
        });
        for completion in offer.items.iter().take(10) {
            let edit = completion.edits[0].clone();
            let offer = offer.clone();
            let doc = current.clone();
            look::button(w, bar, &completion.label, move |w| {
                w.set(options, None);
                if offer.current(&doc.borrow(), item) {
                    editor::replace(w, &doc, item, edit.range.clone(), &edit.text);
                    w.set_focus(doc.borrow().view_node(item));
                }
            });
        }
    });
}
