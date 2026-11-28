//! The area or Record selection of one map. The adapter returns only permitted
//! locations. A live marker expires locally even while another lookup is pending.
use super::{castle::{Castle,Task,VIEW},*};
use lince_map::{Bounds,Camera,Coordinate};
use lince_content::{rows::NodeKind,style::Visual};
use std::time::{Duration,Instant};

#[derive(Clone,PartialEq,Eq)]
pub struct Area{pub id:String,pub name:String,pub query:Arc<str>}
pub type Areas = fn(&mut World,ItemId,u8)->Vec<Area>;
pub type ParseReference=fn(&str)->Result<lince_tool_hosts::MapTarget,String>;
#[derive(Clone,Serialize,Deserialize)]
pub struct Scope{
    pub records:Vec<String>,pub person:String,pub authority:Option<String>,pub invitation:Option<String>,pub query:Option<serde_json::Value>,
    pub bounds:Bounds,pub after:Option<String>,pub live:bool,pub saved:bool,
}
#[derive(Clone,PartialEq)]
pub struct Marker{pub record:String,pub point:Coordinate,pub radius:Option<u32>,pub live:bool,pub until:Option<Instant>}
#[derive(Default,Clone,PartialEq)]
pub struct Page{pub names:Vec<(String,String)>,pub markers:Vec<Marker>,pub next:Option<String>,pub warning:Option<String>}
pub struct Feed{
    pub areas:Areas,pub workspace:u8,parse:ParseReference,
    pub invitation:RefCell<Option<String>>,pub scope:Signal<()>,page:Signal<Arc<Page>>,pub(super) cursor:Signal<Option<String>>,listing:Signal<usize>,
    layers:Signal<[bool;3]>, auto:Cell<bool>, pub public: RefCell<Vec<Marker>>,
}
impl Feed{
    pub fn new(w:&mut World,workspace:u8,areas:Areas,parse:ParseReference,auto:bool)->Self{Self{workspace,areas,parse,invitation:Default::default(),scope:w.signal(()),page:w.signal(Arc::new(Page::default())),cursor:w.signal(None),listing:w.signal(0),layers:w.signal([true;3]),auto:Cell::new(auto),public:Default::default()}}
}
impl Castle{
    pub fn target(&self,w:&mut World,t:lince_tool_hosts::MapTarget){
        let mut saved=self.saved.borrow_mut();
        saved.records=t.records;saved.person=t.person;saved.authority_node_id=t.authority;saved.area=None;drop(saved);
        self.feed.invitation.replace(t.invitation);self.reset_feed(w,true);
    }
    pub fn public_areas(self: &Rc<Self>, w: &mut World, areas: [(f64, f64, u32); 2], deadline: Instant) {
        self.target(w, Default::default());
        self.feed.public.replace(areas.into_iter().enumerate().map(|(i, (latitude, longitude, radius))| Marker {
            record: ["Origin", "Destination"][i].into(),
            point: Coordinate { latitude, longitude },
            radius: Some(radius),
            live: false,
            until: Some(deadline),
        }).collect());
        let map = self.clone();
        let delay = deadline.saturating_duration_since(Instant::now()).as_nanos() as u64;
        w.after(delay, move |w| {
            if map.feed.public.borrow().first().is_some_and(|m| m.until == Some(deadline)) {
                map.reset_feed(w, false);
                w.set(map.status, "Public announcement expired".into());
            }
        });
        let origin = self.feed.public.borrow()[0].clone();
        self.center_marker(w, &origin);
        w.notify(self.feed.scope.id);
    }
    fn reset_feed(&self,w:&mut World,auto:bool){
        self.navigation.clear_route(w);self.feed.auto.set(auto);self.feed.public.borrow_mut().clear();self.private_center.set(false);
        w.set(self.feed.cursor,None);w.set(self.feed.listing,0);w.set(self.feed.page,Arc::new(Page::default()));
        if let Some(id)=w.get(self.job){w.forget_run(id);w.set(self.job,None);}
        w.set(self.selection,None);w.set(self.picked,None);self.anchor.take();w.set(self.camera,Camera::default());w.notify(self.feed.scope.id);
    }
    pub(super) fn feed_controls(self:&Rc<Self>,w:&mut World,parent:NodeIdx){
        let picker=w.signal(0u8);let row=look::row(w,parent,4.);
        for (i,name) in [(1,"Protein source"),(2,"Shared location"),(3,"Choose Record")]{
            look::button(w,row,name,move|w|{let old=w.get(picker);w.set(picker,if old==i{0}else{i});});
        }
        let p=self.clone();look::button(w,row,"Go to Record",move|w|{
            let page=w.get(p.feed.page);if let Some(m)=page.markers.iter().find(|m|m.until.is_none_or(|d|d>Instant::now())){p.center_marker(w,m);}
            else{w.set(p.status,"No permitted location for this Record".into());}
        });
        let p=self.clone();w.effect(move|w|match w.get(picker){
            1=>{for a in (p.feed.areas)(w,p.item,p.feed.workspace){
                let c=p.clone();look::button(w,parent,&a.name,move|w|{
                    let mut s=c.saved.borrow_mut();s.area=Some(a.id.clone());s.records.clear();s.authority_node_id=None;s.person.clear();drop(s);
                    c.feed.invitation.take();c.reset_feed(w,true);w.set(picker,0);
                });
            }},
            2|3=>{let reference=w.get(picker)==2;
                let field=look::input(w,parent,LayoutStyle::default().w(Sizing::Fill(1.)),if reference{"Lince location reference"}else{"Record uid"},"",1024);
                let c=p.clone();look::button(w,parent,"Open location",move|w|{
                    let value=look::field_text(w,field);
                    let target=if reference{(c.feed.parse)(&value)}else if !value.is_empty(){
                        Ok(lince_tool_hosts::MapTarget{records:vec![value],..Default::default()})
                    }else{Err("Choose a Record first".into())};
                    match target{Ok(t)=>{c.target(w,t);w.set(picker,0);},Err(e)=>w.set(c.status,e.into())}
                });
            },_=>()
        });
        let p=self.clone();w.effect(move|w|{
            let layers=w.get(p.feed.layers);let row=look::row(w,parent,4.);
            for (i,label) in ["Saved locations","Live locations","Public areas"].into_iter().enumerate(){
                let p=p.clone();look::button(w,row,&format!("{} {label}",if layers[i]{"✓"}else{"○"}),move|w|{
                    let mut v=w.get(p.feed.layers);v[i]=!v[i];w.set(p.feed.layers,v);
                });
            }
        });
        let p=self.clone();w.effect(move|w|{
            w.get(p.feed.scope);let camera=w.get(p.camera);let [width,height]=w.item_size(p.item);
            let size=[(width-22.).clamp(80.,1536.) as f64,(height*0.53).clamp(100.,768.) as f64];
            let saved=p.saved.borrow();let cursor=w.get(p.feed.cursor);let [places,live,_]=w.get(p.feed.layers);
            let query=if let Some(key)=&saved.area{
                let Some(area)=(p.feed.areas)(w,p.item,p.feed.workspace).into_iter().find(|a|&a.id==key)else{return;};
                let Ok(query)=serde_json::from_str(&area.query) else{return;};Some(query)
            }else{None};
            if saved.records.is_empty() && query.is_none(){return;}
            let scope=Scope{records:saved.records.clone(),person:saved.person.clone(),authority:saved.authority_node_id.clone(),invitation:p.feed.invitation.borrow().clone(),query,bounds:camera.area([0.,0.],size,size),after:cursor,live,saved:places};
            drop(saved);
            let Ok(json)=serde_json::to_string(&Task::Feed(scope))else{return};
            let id=w.run(Some(p.item),None,&format!("{VIEW}{json}"));
            let c=p.clone();
            w.on_cleanup(move|w|{w.forget_run(id);w.set(c.feed.page,Arc::new(Page::default()));});
            let c=p.clone();w.effect(move|w|{
                let Some(state)=w.run_state(id)else{return};
                if let RunState::Failed(e)=&state{w.set(c.feed.page,Arc::new(Page::default()));w.set(c.status,e.clone());return;}
                let page=state.reply().or_else(||state.progress().and_then(|p|p.partial.as_ref())).and_then(|r|r.get::<Arc<Page>>());
                if let Some(page)=page{
                    w.set(c.feed.page,page.clone());
                    if let Some(warning)=&page.warning{w.set(c.status,warning.as_str().into());}
                    if let Some(marker)=page.markers.first().filter(|_|c.feed.auto.replace(false)){c.center_marker(w,marker);}
                }
            });
        });
        let p=self.clone();w.effect(move|w|{
            let page=w.get(p.feed.page);let offset=w.get(p.feed.listing).min(page.names.len().saturating_sub(1)/12);let row=look::row(w,parent,4.);
            if offset>0{let s=p.feed.listing;look::button(w,row,"Previous Records",move|w|w.set(s,offset-1));}
            if (offset+1)*12<page.names.len(){let s=p.feed.listing;look::button(w,row,"More Records",move|w|w.set(s,offset+1));}
            if let Some(next)=page.next.clone(){let p=p.clone();look::button(w,row,"Next locations",move|w|{w.set(p.feed.listing,0);w.set(p.feed.cursor,Some(next.clone()));});}
            if w.get(p.feed.cursor).is_some(){let p=p.clone();look::button(w,row,"First locations",move|w|{w.set(p.feed.listing,0);w.set(p.feed.cursor,None);});}
            for (id,title) in page.names.iter().skip(offset*12).take(12){
                if let Some(marker)=page.markers.iter().find(|m|&m.record==id).cloned(){let c=p.clone();look::button(w,parent,title,move|w|c.center_marker(w,&marker));}
                else{look::label(w,parent,look::SMALL,look::MUTED,title);}
            }
        });
    }
    fn center_marker(&self,w:&mut World,m:&Marker){
        if m.until.is_some_and(|t|t<=Instant::now()){return;}
        self.private_center.set(true);let mut c=w.peek(self.camera).unwrap_or_default();c.center=m.point;c.zoom=c.zoom.max(10.);self.move_to(w,c);
    }
    pub(super) fn markers(self:&Rc<Self>,w:&mut World,view:NodeIdx,size:[f64;2]){
        let p=self.clone();let tick=w.signal(());
        w.effect(move|w|{
            w.get(tick);w.get(p.feed.scope);let page=w.get(p.feed.page);let camera=w.get(p.camera);let layers=w.get(p.feed.layers);let now=Instant::now();let mut next:Option<Instant>=None;
            for (m,show) in page.markers.iter().map(|m|(m,if m.live{layers[1]}else{layers[0]})).chain(p.feed.public.borrow().iter().map(|m|(m,layers[2]))){
                if !show || m.until.is_some_and(|t|t<=now){continue;}
                if let Some(t)=m.until{next=Some(next.map_or(t,|v|t.min(v)));}
                let at=camera.screen(m.point,size);
                let radius=m.radius.map_or(5.,|r|(f64::from(r)/(camera.resolution()*m.point.latitude.to_radians().cos().max(0.001))).clamp(2.,4096.)) as f32;
                let diameter=radius*2.;
                let col=if m.live{look::ACCENT}else{look::INK};
                w.node(view,NodeKind::Box,LayoutStyle{free_pos:[at[0] as f32-radius,at[1] as f32-radius],..Default::default()}.fixed(diameter,diameter),Visual{border:2.,border_colour:col,fill:if m.radius.is_some(){0}else{col},radius,..Visual::NONE});
            }
            if let Some(t)=next{w.after(t.saturating_duration_since(now).max(Duration::from_millis(1)).as_nanos().min(u128::from(u64::MAX)) as u64,move|w|w.notify(tick.id));}
        });
    }
}
