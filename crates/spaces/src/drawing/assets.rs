use super::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const PREFIX: &str = "spaces.drawing.asset ";
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Format {
    Drawing,
    Png,
    Webp,
}
#[derive(Serialize, Deserialize)]
pub enum Command {
    Get(String),
    Put {
        record: RecordId,
        format: Format,
        drawing: Drawing,
    },
}
pub enum Asset {
    Picture(Arc<[u8]>),
    Drawing(Drawing, Arc<[u8]>),
    Stored(String),
}

pub struct Registry {
    open: RefCell<BTreeMap<NodeIdx, (ItemId, RecordId)>>,
    changed: Signal<()>,
    place: Place,
}
impl Registry {
    pub fn install(w: &mut World, place: Place) {
        let reg = Rc::new(Self {
            open: Default::default(),
            changed: w.signal(()),
            place,
        });
        w.set_ext(reg.clone());
        let p = reg.clone();
        w.set_ext(Rc::new(lince_component_hosts::DrawingDescription(Rc::new(
            move |w, col, tabs, record| {
                let item = w.rows.item[col as usize];
                p.open.borrow_mut().insert(col, (item, record));
                w.notify(p.changed.id);
                let c = p.clone();
                w.on_cleanup(move |w| {
                    c.open.borrow_mut().remove(&col);
                    w.notify(c.changed.id);
                });
                let place = p.place;
                look::button(w, tabs, "Draw…", move |w| {
                    place(w, Drawing::default(), Some((record, None)))
                });
            },
        ))));
        w.set_ext(Rc::new(lince_component_hosts::DrawingAsset(Rc::new(
            move |w, row, source, alt| {
                reg.picture(w, row, source, alt);
            },
        ))));
    }
    fn owner(&self, w: &World, mut n: NodeIdx) -> Option<RecordId> {
        let registry = self.open.borrow();
        while w.rows.is_live(n) {
            if let Some(&(_, record)) = registry.get(&n) {
                return Some(record);
            }
            let parent = *w.rows.parent.get(n as usize)?;
            if parent == n {
                return None;
            }
            n = parent;
        }
        None
    }
    fn picture(&self, w: &mut World, row: NodeIdx, source: &str, alt: &str) {
        let owner = self.owner(w, row);
        let item = w.rows.item[row as usize];
        let Ok(body) = serde_json::to_string(&Command::Get(source.into())) else {
            return;
        };
        let id = w.run(Some(item), None, &format!("{PREFIX}{body}"));
        w.on_cleanup(move |w| w.forget_run(id));
        let source = source.to_owned();
        let name = if alt.is_empty() { "Drawing" } else { alt }.to_owned();
        let place = self.place;
        w.effect(move |w| {
            let Some(state) = w.run_state(id) else { return };
            let result = state.reply().and_then(|r| r.get::<Asset>());
            let bytes = match result {
                Some(Asset::Drawing(d, png)) => {
                    if let Some(record) = owner {
                        let d = d.clone();
                        let source = source.clone();
                        look::button(w, row, "Edit drawing…", move |w| {
                            place(w, d.clone(), Some((record, Some(source.clone()))))
                        });
                    }
                    png
                }
                Some(Asset::Picture(png)) => png,
                _ => {
                    let note = match &state {
                        lince_content::runs::RunState::Failed(s) => s.as_ref(),
                        _ => "Loading description asset…",
                    };
                    look::label(w, row, look::SMALL, look::MUTED, note);
                    return;
                }
            };
            let key = w.image_from_bytes(bytes.clone());
            let n = w.image(
                row,
                LayoutStyle::default().w(Sizing::Fill(1.)).h(Sizing::Fit),
                Visual::NONE,
                key,
                ImageFit::Contain,
            );
            w.semantics(
                n,
                Semantics {
                    role: Role::Image,
                    name: Some(name.as_str().into()),
                    ..Default::default()
                },
            );
        });
    }
    /// "Choose description…" in `row`; the open descriptions to choose from in `parent`.
    pub(super) fn destinations(
        self: &Rc<Self>,
        w: &mut World,
        row: NodeIdx,
        parent: NodeIdx,
        c: Rc<Canvas>,
    ) {
        let show = w.signal(false);
        Canvas::button(w, row, "Choose description…", move |w| {
            let open = w.get(show);
            w.set(show, !open);
        });
        let p = self.clone();
        w.effect(move |w| {
            if !w.get(show) {
                return;
            }
            w.get(p.changed);
            let source = w.cell_source(c.item);
            let destinations = p
                .open
                .borrow()
                .values()
                .filter(|(item, _)| w.cell_source(*item) == source)
                .filter_map(|(item, r)| Some((*r, w.items.get(item)?.title.clone())))
                .collect::<BTreeMap<_, _>>();
            if destinations.is_empty() {
                look::label(
                    w,
                    parent,
                    look::BODY,
                    look::INK,
                    "Open an editable Record description first.",
                );
            }
            for (r, name) in destinations {
                let c = c.clone();
                Canvas::button(w, parent, &format!("Use {name}"), move |w| {
                    c.target.set(Some(r));
                    c.replace.take();
                    w.set(show, false);
                    w.set(c.status, "Description selected".into());
                });
            }
        });
    }
}

pub type Place = fn(&mut World, Drawing, Option<(RecordId, Option<String>)>);
impl Canvas {
    pub(super) fn insert(self: &Rc<Self>, w: &mut World, format: Format) {
        let Some(record) = self.target.get() else {
            w.set(self.status, "Choose an editable description".into());
            return;
        };
        let Some(reg) = w.ext::<Registry>() else {
            return;
        };
        let destination = reg.open.borrow().values().find_map(|&(owner, r)| {
            (record == r && w.cell_source(owner) == w.cell_source(self.item)).then_some(owner)
        });
        let Some(owner) = destination else {
            w.set(
                self.status,
                "Reopen the editable description to insert the drawing".into(),
            );
            return;
        };
        let Some(field) = w.schema.id("body") else {
            return;
        };
        if self.saving.replace(true) {
            return;
        }
        let source = self.replace.borrow().clone();
        let before = w.store.peek(record, field).display();
        let caret = w
            .fields
            .iter()
            .find_map(|(&n, f)| match f.binding {
                lince_content::world::FieldBinding::Cell {
                    record: r,
                    field: b,
                } if r == record && b == field && w.rows.item[n as usize] == owner => {
                    Some(f.field.selection_bytes().0)
                }
                _ => None,
            })
            .unwrap_or(before.len())
            .min(before.len());
        let cmd = Command::Put {
            record,
            format,
            drawing: (*self.data()).clone(),
        };
        let body = match serde_json::to_string(&cmd) {
            Ok(s) => s,
            Err(e) => {
                self.saving.set(false);
                w.set(self.status, e.to_string().into());
                return;
            }
        };
        let id = w.run(Some(self.item), Some(record), &format!("{PREFIX}{body}"));
        let c = self.clone();
        w.on_run_end(id,move|w,state|{
            c.saving.set(false);
            let result=(||{
                let Some(Asset::Stored(reference))=state.reply().and_then(|r|r.get::<Asset>())else{
                    return Err(match state{lince_content::runs::RunState::Failed(e)=>e.to_string(),_=>"Drawing was not saved".into()});
                };
                if !reg.open.borrow().values().any(|&(item,r)|item==owner&&r==record) || w.cell_source(c.item)!=w.cell_source(owner) {
                    return Err("Description was closed while saving".into());
                }
                let now=w.store.peek(record,field).display();
                let (at,delete,insert)=if let Some(old)=&source{
                    let mut matches=now.match_indices(old);let Some((at,_))=matches.next()else{return Err("The original drawing reference changed".into())};
                    if matches.next().is_some(){return Err("The original drawing appears more than once; choose a destination to insert a copy".into())}
                    (at,old.len(),reference.clone())
                }else{
                    if before!=now{return Err("The description changed. Choose the insertion position and try again".into())}
                    (caret,0,format!("\n![Drawing]({reference})\n"))
                };
                if now.chars().count()-now[at..at+delete].chars().count()+insert.chars().count()>65536 || !w.edit_text(record,field,at,delete,&insert){return Err("Description could not accept this drawing".into())}
                c.replace.replace(Some(reference.clone()));Ok(())
            })();
            w.set(c.status,result.err().unwrap_or_else(||"Inserted into the description".into()).into());w.forget_run(id);
        });
    }
}
