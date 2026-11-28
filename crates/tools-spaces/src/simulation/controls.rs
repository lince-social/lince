use super::{Answer, Command, Draft, Evidence, Folder, Operation as Op, Types, PREFIX};
use lince_content::{
    bus::MutationId,
    reactive::{RtExt, Signal}, rows::{NodeIdx, NodeKind, Role, Semantics},
    runs::RunState, style::{LayoutStyle, Sizing, Visual},
    vocab::{FileMode, FileScope, ItemId}, world::{Builder, FieldBinding, ShellEvent, World},
};
use lince_controls::look;
use serde_json::{Value, json};
use std::{cell::{Cell, RefCell}, rc::Rc, sync::Arc};

#[derive(Clone, Copy)]
enum Pick { Source, Output, Run }
pub struct Castle {
    pub(super) item: ItemId, pub(super) draft: RefCell<Draft>,
    pub(super) answer: RefCell<Arc<Answer>>,
    pub(super) frozen:RefCell<Option<Arc<Answer>>>,
    reported:Cell<Option<(MutationId,u64)>>,
    stop_requested:Cell<Option<MutationId>>,
    job: Signal<Option<MutationId>>, pub(super) note: Signal<Arc<str>>,
    pub(super) editor: Cell<Option<NodeIdx>>,
    pub(super) version: Signal<u64>, pick: Cell<Option<Pick>>,
    pub(super) types: Types,
}
impl Castle {
    pub fn new(w:&mut World,item:ItemId,draft:Draft,types:Types)->Rc<Self> {
        Rc::new(Self {item,draft:RefCell::new(draft),answer:Default::default(),
            frozen:Default::default(),reported:Cell::new(None),stop_requested:Cell::new(None),
            job:w.signal(None),note:w.signal("Press Run or Next event to begin".into()),
            editor:Cell::new(None),version:w.signal(0),pick:Cell::new(None),types})
    }
    pub fn snapshot(&self) -> String {
        serde_json::to_string(&*self.draft.borrow()).unwrap_or_default()
    }
    pub(super) fn changed(&self,w:&mut World) {
        let next=w.peek(self.version).unwrap_or_default().wrapping_add(1);
        w.set(self.version,next);
    }
    pub(super) fn set_source(&self,w:&mut World,text:String) {
        if let Some(e)=self.editor.get(){w.set_field_text(e,&text);}
        self.draft.borrow_mut().scenario=text;
        self.changed(w);
    }
    pub(super) fn edit(&self,w:&mut World,update:impl FnOnce(&mut Value)->Result<(),String>) {
        self.apply(w,update);
    }
    pub(super) fn apply(&self,w:&mut World,update:impl FnOnce(&mut Value)->Result<(),String>) -> bool {
        let result: Result<(), String> = (|| {
            let mut v:Value=serde_json::from_str(&self.draft.borrow().scenario).map_err(|e|e.to_string())?;
            update(&mut v)?;
            (self.types.validate)(&v)?;
            let raw=serde_json::to_string_pretty(&v).map_err(|e|e.to_string())?;
            if raw.len()>1024*1024{return Err("Simulation setup exceeds one MiB".into())}
            self.set_source(w,raw);
            Ok(())
        })();
        let accepted=result.is_ok();
        w.set(self.note,result.err().unwrap_or_else(||"Draft updated".into()).into());
        accepted
    }
    pub(super) fn field(&self,w:&mut World,parent:NodeIdx,name:&str,initial:&str,max:usize)->NodeIdx {
        look::label(w,parent,look::SMALL,look::MUTED,name);
        look::input(w,parent,LayoutStyle::default().w(Sizing::Fill(1.)),name,initial,max)
    }
    pub(super) fn multiline(w:&mut World,parent:NodeIdx,name:&str,text:&str,height:f32,max:usize)->NodeIdx {
        let e=w.field(parent,LayoutStyle::default().w(Sizing::Fill(1.)).h(Sizing::Fixed(height)),look::field_visual(),
            look::text(look::BODY,look::INK),FieldBinding::Local,true);
        w.semantics(e,Semantics{role:Role::TextInput,name:Some(name.into()),..Default::default()});
        if let Some(field)=w.fields.get_mut(&e){field.field.max_chars=max;}
        w.set_field_text(e,text);
        e
    }
    pub fn builder(self:&Rc<Self>)->Builder {
        let castle=self.clone();
        Rc::new(move |w,_,root| {
            let p=&castle;
            let body=w.node(root,NodeKind::Scroll,LayoutStyle::column().w(Sizing::Fill(1.)).h(Sizing::Fill(1.)).scroll_y().gap(5.).pad(8.),Visual::NONE);
            let row=look::row(w,body,4.);
            let form=w.signal(0u64);
            for (i,label) in ["Daily Karma","Four Organs","Two Organs","Transfer","Current database"].iter().enumerate() {
                let p=p.clone();
                look::button(w,row,label,move|w| {
                    if w.peek(p.job).flatten().is_some(){w.set(p.note,"Stop the current run before replacing its setup".into());return}
                    let mut draft=(p.types.preset)(i);
                    draft.output=p.draft.borrow().output.clone();
                    p.draft.replace(draft);p.answer.replace(Default::default());p.frozen.take();
                    let v=w.peek(form).unwrap_or_default();w.set(form,v.wrapping_add(1));p.changed(w);
                    w.set(p.note,"Scenario prepared".into());
                });
            }
            let c=p.clone();
            w.effect(move|w|{w.get(form);w.untrack(|w|c.inputs(w,body));});
            let row=look::row(w,body,4.);
            for (pick,label) in [(Pick::Source,"Seed and case folder"),(Pick::Output,"Save runs in…"),(Pick::Run,"Choose saved run")] {
                let p=p.clone();
                look::button(w,row,label,move|w| {
                    p.pick.set(Some(pick));let mode=if matches!(pick,Pick::Run){FileMode::Read}else{FileMode::ReadWrite};
                    w.pick_file(p.item,mode,FileScope::Folder,false);
                });
            }
            let c=p.clone();
            w.on_shell(Rc::new(move|w,event|match event{
                ShellEvent::FileGranted{item,grants} if *item==c.item => {
                    if let (Some(pick),Some(g))=(c.pick.take(),grants.first()){
                        let choice=Folder::Grant(g.source.to_string());
                        let mut d=c.draft.borrow_mut();
                        match pick {
                            Pick::Source=>d.source=choice, Pick::Run=>{d.run=Some(choice);c.frozen.take();},
                            Pick::Output=>{if matches!(d.source,Folder::WithinOutput(_)){d.source=Folder::Private;}
                                d.run=None;d.output=choice;c.frozen.take();}
                        }
                        drop(d);c.changed(w);w.set(c.note,format!("Selected {}",g.name).into());
                    }
                }
                ShellEvent::FileRefused{item,reason} if *item==c.item && c.pick.take().is_some()=>w.set(c.note,reason.clone().into()),
                _=>()
            }));
            p.buttons(w,body,&[("Use Lingua seed",Op::Lingua),("Check setup",Op::Validate),("Save case",Op::SaveCase),
                ("Run case folder",Op::Cases),("Resume search",Op::Search),("Compare with baseline",Op::Compare)]);
            p.buttons(w,body,&[("Run / Resume",Op::Run),("Pause",Op::Pause),("Next event",Op::Step),("Run through",Op::Through),
                ("Stop",Op::Stop),("Replay",Op::Replay),("Inspect",Op::Inspect),("Inspect other comparison run",Op::InspectOther),("Reduce failure",Op::Reduce)]);
            let c=p.clone();look::status(w,body,"Simulation",move|w| w.get(c.job).and_then(|id|w.run_state(id))
                .and_then(|s|s.progress().and_then(|p|p.note.clone())).unwrap_or_else(||w.get(c.note)));
            p.evidence(w,body);p.sections(w,body);
            let c=p.clone();
            w.on_cleanup(move |w|{
                c.editor.set(None);c.pick.take();
                if let Some(id)=w.peek(c.job).flatten(){w.set(c.job,None);w.forget_run(id);}
            });
        })
    }
    fn inputs(self:&Rc<Self>,w:&mut World,parent:NodeIdx) {
        let d=self.draft.borrow().clone();
        let scenario=Self::multiline(w,parent,"Cells, seeds, events, checks and limits",&d.scenario,220.,1024*1024);
        self.editor.set(Some(scenario));
        let fields=[("Seed Cell",&d.selected_cell),("Search cases",&d.count),("Run through (UTC date or milliseconds)",&d.through),
            ("Record UID or slug",&d.record),("Saved check set",&d.set_name)].map(|(name,value)|self.field(w,parent,name,value,4096));
        let c=self.clone();w.effect(move|w|{
            if let Some((text,_))=w.field_value(scenario){
                let mut d=c.draft.borrow_mut();
                if d.scenario!=&*text{d.scenario=text.to_string();drop(d);c.changed(w);}
            }
        });
        let c=self.clone();w.effect(move|w|{
            let [cell,count,through,record,set]=fields.map(|f|w.field_value(f).map(|(v,_)|v.to_string()).unwrap_or_default());
            let mut d=c.draft.borrow_mut();d.selected_cell=cell;d.count=count;d.through=through;d.record=record;d.set_name=set;
        });
    }
    pub(super) fn buttons(self:&Rc<Self>,w:&mut World,parent:NodeIdx,ops:&[(&str,Op)]) {
        let row=look::row(w,parent,4.);
        for &(label,op) in ops {let c=self.clone();look::button(w,row,label,move|w|c.issue(w,op));}
    }
    fn acknowledge_step(&self,w:&mut World,id:MutationId,steps:u64) {
        if steps>0 && self.reported.get()!=Some((id,steps)) {
            self.reported.set(Some((id,steps))); w.report_operation(self.item,"step a simulation");
        }
    }
    fn issue(self:&Rc<Self>,w:&mut World,op:Op) {
        let active=w.peek(self.job).flatten();
        let before=self.draft.borrow().clone();
        let command=match active {
            Some(id) if matches!(op,Op::Run|Op::Pause|Op::Step|Op::Through|Op::Stop)=>Command::Control{id,operation:op,through:before.through.clone()},
            Some(_)=>{w.set(self.note,"Finish the active job first".into());return}
            None=>Command::Start{draft:before.clone(),operation:op},
        };
        if op==Op::Stop { self.stop_requested.set(active); }
        let Ok(body)=serde_json::to_string(&command)else{return};
        let id=w.run(Some(self.item),None,&format!("{PREFIX}{body}"));
        if active.is_none(){w.set(self.job,Some(id));}
        let c=self.clone();
        w.on_run_end(id,move|w,state|{
            let answer=state.reply().and_then(|r|r.get::<Arc<Answer>>());
            if active.is_none() && w.peek(c.job).flatten()==Some(id){
                w.set(c.job,None);
                if let Some(a)=answer {
                    if c.draft.borrow().scenario==before.scenario {
                        let mut d=c.draft.borrow_mut();
                        if let Some(run)=&a.selected_run{d.run=Some(run.clone());}
                        if let Some(source)=&a.sources{d.source=source.clone();d.current_database=false;}
                        if let Some(set)=&a.saved_set{d.saved_set=Some(set.clone());}
                        drop(d);
                        if let Some(s)=&a.scenario{c.set_source(w,s.clone());}
                        if op==Op::Lingua{c.draft.borrow_mut().current_database=false;}
                        if op==Op::LoadChecks && let Some(set)=&a.saved_set{c.edit(w,|v|{v["checks"]=set["checks"].clone();Ok(())});}
                    }
                    if matches!(op,Op::Run|Op::Through|Op::Step) {c.acknowledge_step(w,id,a.single_steps);}
                    if c.stop_requested.get()==Some(id) && a.stopped {
                        c.stop_requested.set(None);w.report_operation(c.item,"stop a simulation");
                    }
                    if a.completed_scenario.is_some() {c.frozen.replace(Some(a.clone()));}
                    c.answer.replace(a.clone());c.changed(w);
                    w.set(c.note,a.status.as_str().into());
                }
            }
            if let RunState::Failed(error)=state {w.set(c.note,error.clone());}
            w.forget_run(id);
        });
    }
    fn evidence(self:&Rc<Self>,w:&mut World,parent:NodeIdx) {
        let section=w.signal(Evidence::Result);let offset=w.signal(0usize);
        let row=look::row(w,parent,4.);
        for (label,kind) in [("Result",Evidence::Result),("Rule cycles",Evidence::Cycles),("Changes",Evidence::Events),
            ("Quantity timeline",Evidence::Timeline),("Failures",Evidence::Findings),("Captured Records",Evidence::Records),("Saved scenario",Evidence::Scenario)]{
            look::button(w,row,label,move|w|{w.set(section,kind);w.set(offset,0);});
        }
        let c=self.clone();
        w.effect(move|w|{
            w.get(c.version);let section=w.get(section);let index=w.get(offset);
            let active=w.get(c.job);
            let live=active.and_then(|id| w.run_state(id)).and_then(|s|s.progress()?.partial.as_ref()?.get::<Arc<Answer>>().cloned());
            if let Some(a)=live {
                if let Some(id)=active {c.acknowledge_step(w,id,a.single_steps);}
                look::paragraph(w,parent,look::SMALL,look::INK,&a.evidence);return;
            }
            let answer=c.answer.borrow();let Some(pages)=&answer.pages else{
                if !answer.evidence.is_empty(){look::paragraph(w,parent,look::SMALL,look::INK,&answer.evidence);}
                return;
            };
            let (total,content)=pages.page(section,index);let shown=index.min(total.saturating_sub(1));
            let row=look::row(w,parent,4.);
            if shown>0{look::button(w,row,"Previous page",move|w|w.set(offset,shown-1));}
            if shown+1<total{look::button(w,row,"Next page",move|w|w.set(offset,shown+1));}
            look::label(w,row,look::SMALL,look::MUTED,&format!("Page {} of {total}",shown+1));
            look::paragraph(w,parent,look::SMALL,look::INK,&content);
        });
    }
    pub fn limits(&self,token:u64)->Arc<str> {
        let data=serde_json::from_str::<Value>(&self.draft.borrow().scenario).ok().and_then(|s|{
            let span=s["end_ms"].as_i64()?.checked_sub(s["start_ms"].as_i64()?)?;
            Some(json!({"for":token,"span_ms":span,"evaluations":s["limits"]["rule_evaluations"],"wall_ms":s["limits"]["wall_time_ms"],
                "checks":s["checks"],"checks_start_ms":s["start_ms"],"checking":s["checking"],"steps":s["limits"]["steps"],"evidence_bytes":s["limits"]["evidence_bytes"]}))
        }).unwrap_or_else(||json!({"for":token,"error":"Correct this Simulation Castle’s scenario first"}));
        data.to_string().into()
    }
}
