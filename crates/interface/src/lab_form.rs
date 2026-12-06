//! Native editable Laboratory forms with one accepted document per placed item.
//! Reducers return a complete candidate. A failed preview/edit leaves the saved source intact.
use lince_content::{
    reactive::RtExt,
    rows::NodeKind,
    style::{LayoutStyle, Sizing, Visual},
    vocab::ItemId,
    world::World,
};
use lince_controls::look;
use lince_scene::{Pid, Text, Value};
use std::{cell::RefCell, rc::Rc, sync::Arc};
pub(crate) struct Form {
    pub initial: &'static str,
    pub fields: &'static [(&'static str, &'static str)],
    pub actions: &'static [&'static str],
    pub describe: fn(&str) -> Result<String, String>,
    pub edit: fn(&str, &str, &[String]) -> Result<(String, String), String>,
    /// The fields' text read back from an accepted document, in field order (`None`, or a field
    /// past the end: its default), so a reopened form shows what was accepted, not the defaults.
    pub fields_of: fn(&str) -> Vec<Option<String>>,
}
/// `fields_of` for a document that is the fields joined by `sep`: each part, when there are as
/// many parts as fields.
pub(crate) fn joined<const N: usize>(doc: &str, sep: char) -> Vec<Option<String>> {
    let parts: Vec<_> = doc.split(sep).map(|p| Some(p.to_owned())).collect();
    if parts.len() == N { parts } else { Vec::new() }
}
#[derive(Clone, Copy)]
pub(crate) struct FileExchange {
    pub read: fn(&str) -> Result<String, String>,
    pub write: fn(&str) -> Result<String, String>,
}
pub(crate) type StudyReport = Rc<RefCell<Option<(String, String)>>>;
pub(crate) trait FormSource {
    fn extra(
        &self,
        _w: &mut World,
        _body: lince_content::rows::NodeIdx,
        _doc: Rc<RefCell<String>>,
        _status: lince_content::reactive::Signal<Arc<str>>,
        _study: StudyReport,
    ) {
    }

    fn parts(&self) -> (&Form, Option<FileExchange>);
}
impl FormSource for Form {
    fn parts(&self) -> (&Form, Option<FileExchange>) {
        (self, None)
    }
}
impl FormSource for (Form, FileExchange) {
    fn parts(&self) -> (&Form, Option<FileExchange>) {
        (&self.0, Some(self.1))
    }
}
pub(crate) fn open(
    w: &mut World,
    item: ItemId,
    title: &str,
    settings: &[(Text, Value)],
    pid: Pid,
    model: &'static impl FormSource,
) {
    let (form, files) = model.parts();
    const KEY: &str = "document";
    let source = settings
        .iter()
        .find_map(|(k, v)| match v {
            Value::Text(text) if &**k == KEY => Some(text.to_string()),
            _ => None,
        })
        .unwrap_or_else(|| form.initial.to_owned());
    let source = Rc::new(RefCell::new(source));
    let saved = source.clone();
    let study: StudyReport = Rc::new(RefCell::new(settings.iter().find_map(|(key, value)| {
        if key.as_ref() == "linked-study.v1"
            && let Value::Text(text) = value
        {
            serde_json::from_str(text).ok()
        } else {
            None
        }
    })));
    let saved_study = study.clone();
    crate::saving::watch(
        w,
        item,
        pid,
        settings,
        Rc::new(move |_, _| {
            let mut settings = vec![(
                Text::from(KEY),
                Value::Text(Text::from(saved.borrow().as_str())),
            )];
            if let Some((snapshot, result)) = saved_study.borrow().as_ref()
                && snapshot == &*saved.borrow()
                && let Ok(encoded) = serde_json::to_string(&(snapshot, result))
            {
                settings.push((Text::from("linked-study.v1"), Value::Text(encoded.into())));
            }
            settings
        }),
    );
    let title_owned = title.to_owned();
    w.add_item(
        item,
        title,
        Rc::new(move |w, _, root| {
            let frame = look::castle_frame(w, root, &title_owned);
            let body = w.node(
                frame,
                NodeKind::Scroll,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.))
                    .h(Sizing::Fill(1.))
                    .gap(6.)
                    .scroll_y(),
                Visual::NONE,
            );
            let report = w.signal(Arc::<str>::from(
                study.borrow().as_ref()
                    .filter(|(snapshot, _)| snapshot == &*source.borrow())
                    .map(|(_, result)| result.clone())
                    .unwrap_or_else(|| (form.describe)(&source.borrow()).unwrap_or_else(|e| e)),
            ));
            if !w.is_inert(item) {
                model.extra(w, body, source.clone(), report, study.clone());
                // An accepted document (a reopened placement, or an edit before a rebuild) fills
                // the fields; a fresh form shows its defaults.
                let accepted = source.borrow().clone();
                let restored = if accepted == form.initial {
                    Vec::new()
                } else {
                    (form.fields_of)(&accepted)
                };
                let mut inputs = Vec::new();
                for (i, &(label, initial)) in form.fields.iter().enumerate() {
                    let row = look::row(w, body, 6.);
                    look::label(w, row, look::BODY, look::INK, label);
                    let value = restored.get(i).cloned().flatten();
                    inputs.push(look::input(
                        w,
                        row,
                        LayoutStyle::default().w(Sizing::Fill(1.)),
                        label,
                        value.as_deref().unwrap_or(initial),
                        4096,
                    ));
                }
                if let Some(files)=files {
                    let row=look::row(w,body,6.);
                    let path=look::input(w,row,LayoutStyle::default().w(Sizing::Fill(1.)),"Exchange file path","",4096);
                    let generation=Rc::new(std::cell::Cell::new(0u64));
                    for (action,opening) in [("Open file",true),("Publish new file",false)] {
                        let source=source.clone();
                        let generation=generation.clone();
                        look::button(w,row,action,move|w|{
                            let path=look::field_text(w,path);
                            if path.is_empty(){w.set(report,Arc::from("Enter an exchange file path."));return}
                            let ticket=generation.get().wrapping_add(1);generation.set(ticket);
                            let current=generation.clone();let accepted=source.clone();let captured=source.borrow().clone();let prior=captured.clone();
                            w.job(move||->Result<(String,String),String>{
                                use std::io::{Read,Write};
                                if opening {
                                    let mut text=String::new();std::fs::File::open(&path).and_then(|f|f.take(4_194_305).read_to_string(&mut text)).map_err(|e|e.to_string())?;
                                    if text.len()>4_194_304 {return Err("exchange exceeds 4 MiB".into())}
                                    let next=(files.read)(&text)?;let info=(form.describe)(&next)?;
                                    Ok((next,info))
                                }else{
                                    let output=(files.write)(&captured)?;
                                    let mut target=std::fs::File::create_new(&path).map_err(|e|e.to_string())?;
                                    if let Err(e)=target.write_all(output.as_bytes()).and_then(|_|target.sync_all()){
                                        drop(target);let _=std::fs::remove_file(&path);return Err(e.to_string())
                                    }
                                    Ok((captured,format!("Published {path}")))
                                }
                            },move|w,reply|{
                                if current.get()!=ticket || w.peek(report).is_none(){return}
                                let message=match reply {
                                    Ok((next,info)) if *accepted.borrow()==prior=>{*accepted.borrow_mut()=next;info},
                                    Ok(_) if opening=>"The document changed during open; current edits were retained.".into(),
                                    Ok((_,info))=>info,
                                    Err(e)=>format!("Exchange failed · {e}"),
                                };w.set(report,Arc::from(message));
                            });
                        });
                    }
                }
                let inputs = Rc::new(inputs);
                let row = look::wrap_row(w, body);
                for &action in form.actions {
                    let source = source.clone();
                    let inputs = inputs.clone();
                    look::button(w, row, action, move |w| {
                        let values = inputs
                            .iter()
                            .map(|&f| look::field_text(w, f))
                            .collect::<Vec<_>>();
                        let candidate = (form.edit)(&source.borrow(), action, &values);
                        let message = match candidate {
                            Ok((next, output)) => {
                                *source.borrow_mut() = next;
                                output
                            }
                            Err(e) => format!("Edit refused · {e}"),
                        };
                        w.set(report, Arc::from(message));
                    });
                }
            }
            w.effect(move |w| {
                let output = w.get(report);
                w.untrack(|w| {
                    for line in output.lines() {
                        look::paragraph(w, body, look::BODY, look::INK, line);
                    }
                });
            });
        }),
    );
}
