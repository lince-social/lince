use crate::store::{ComponentKinds, Entry};
use lince_content::{vocab::ItemId, world::World};
use lince_scene::{Pid, Text, Value};
use lince_workspace::model::StoreGroup;
pub const ENTRY: Entry = Entry {
    kind: "workspace.specimen_root",
    name: "Macromolecular specimen",
    description: "Macromolecular specimen",
    size: [640., 560.],
    group: StoreGroup::Castles,
};
pub const COMPONENTS: ComponentKinds = ComponentKinds {
    is_kind: |k| k == ENTRY.kind,
    is_default: |_| false,
    declare,
    forget: |_, _| {},
    starting: |_| vec![],
    seeded: "workspace.specimen_root.seeded",
    seed_ops: |_, _| vec![],
};
pub fn declare(
    w: &mut World,
    item: ItemId,
    kind: &str,
    title: &str,
    settings: &[(Text, Value)],
    pid: Pid,
    _ws: u8,
) -> bool {
    if kind != ENTRY.kind {
        return false;
    }
    open(w, item, title, settings, pid);
    true
}
use lince_content::{
    reactive::RtExt,
    rows::NodeKind,
    style::{Dir, LayoutStyle, Sizing, Visual},
};
use lince_controls::look;
use lince_specimen::macromolecule::{MISSING_POSITION, ResidueId, SiteId, read_mmcif};
use std::{
    cell::{Cell, RefCell},
    io::Read,
    rc::Rc,
    sync::Arc,
};
const FIXTURE: &str = include_str!("../../../laboratory/data/hairpin.mmcif");
const LIMIT: u64 = 128 * 1024 * 1024;
struct Model {
    source: Text,
    keys: Vec<SiteId>,
    positions: Vec<[f32; 3]>,
    flags: Vec<u8>,
    sequence: Vec<(String, i32, String, bool)>,
    bounds: ([f32; 3], [f32; 3]),
}
impl Model {
    fn load(source: Text) -> Result<Self, String> {
        let entry = read_mmcif(&source)?;
        let atoms = entry.atoms();
        let (mut low, mut high) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
        for (xyz, flags) in atoms.positions.iter().zip(&atoms.flags) {
            if flags & MISSING_POSITION != 0 {
                continue;
            }
            for i in 0..3 {
                low[i] = low[i].min(xyz[i]);
                high[i] = high[i].max(xyz[i]);
            }
        }
        let sequence = entry
            .sequence
            .iter()
            .flat_map(|(chain, rows)| {
                rows.iter()
                    .map(move |r| (chain.clone(), r.number, r.component.clone(), r.observed))
            })
            .collect();
        Ok(Self {
            keys: entry.sites().to_vec(),
            positions: atoms.positions.clone(),
            flags: atoms.flags.clone(),
            sequence,
            bounds: (low, high),
            source: source.clone(),
        })
    }
}
fn open(w: &mut World, item: ItemId, title: &str, settings: &[(Text, Value)], pid: Pid) {
    let value = |key: &str| {
        settings.iter().find_map(|(k, v)| match v {
            Value::Text(t) if &**k == key => Some(t.clone()),
            _ => None,
        })
    };
    let text = value("mmcif").unwrap_or_else(|| Text::from(FIXTURE));
    let source = Rc::new(RefCell::new(text.clone()));
    let initial = Model::load(text);
    let selected: Rc<RefCell<Option<ResidueId>>> = Rc::new(RefCell::new(
        value("residue").and_then(|s| serde_json::from_str(&s).ok()),
    ));
    let state = Rc::new(RefCell::new(initial));
    let src = source.clone();
    let sel = selected.clone();
    crate::saving::watch(
        w,
        item,
        pid,
        settings,
        Rc::new(move |_, _| {
            let mut out = vec![(Text::from("mmcif"), Value::Text(src.borrow().clone()))];
            if let Some(id) = sel.borrow().as_ref() {
                if let Ok(s) = serde_json::to_string(id) {
                    out.push((Text::from("residue"), Value::Text(Text::from(s.as_str()))));
                }
            }
            out
        }),
    );
    let title = title.to_string();
    let title_for_view = title.clone();
    let serial = Rc::new(Cell::new(0u64));
    w.add_item(item,&title,Rc::new(move|w,_,root|{
  let frame=look::castle_frame(w,root,&title_for_view);
  let body=w.node(frame,NodeKind::Scroll,LayoutStyle::column().w(Sizing::Fill(1.)).h(Sizing::Fill(1.)).scroll_y(),Visual::NONE);
  let refresh=w.signal(0u64);let angle=w.signal(0u8);let page=w.signal(0usize);let status=w.signal(String::new());
  let row=look::row(w,body,5.);let file=look::input(w,row,LayoutStyle::default().w(Sizing::Fill(1.)),"PDBx/mmCIF file","",4096);
  let (s,src,requests)=(state.clone(),source.clone(),serial.clone());
  if !w.is_inert(item){look::button(w,row,"Open structure",move|w|{
   let path=look::field_text(w,file);let generation=requests.get()+1; requests.set(generation);let (s,src,requests)=(s.clone(),src.clone(),requests.clone());
   w.job(move||->Result<Model,String>{
     let text=if path.is_empty(){FIXTURE.to_owned()}else{
      let f=std::fs::File::open(path).map_err(|e|e.to_string())?; let mut v=String::new(); f.take(LIMIT+1).read_to_string(&mut v).map_err(|e|e.to_string())?;
      if v.len() as u64>LIMIT{return Err("structure exceeds 128 MiB".into());}v};
     Model::load(Text::from(text.as_str()))
   },move|w,result|{
    if requests.get()!=generation{return;}
    match result{Ok(m)=>{*src.borrow_mut()=m.source.clone();*s.borrow_mut()=Ok(m);w.set(page,0);w.set_always(refresh,generation);w.set(status,"Opened structure".into());},Err(e)=>w.set(status,e)}
   });
  });}
  look::button(w,row,"Rotate structure",move|w|{let a=w.peek(angle).unwrap_or(0);w.set(angle,(a+1)%12);});
  let field=look::input(w,body,LayoutStyle::default().w(Sizing::Fill(1.)),"Residue note","",2048);
  let (s,src,sel)=(state.clone(),source.clone(),selected.clone());
  if !w.is_inert(item){look::button(w,body,"Save residue note",move|w|{
   let result=(||->Result<(),String>{
    let id=sel.borrow().clone().ok_or("select a residue")?;let raw=src.borrow().clone();
    let mut entry=read_mmcif(&raw)?;entry.annotate(&id,&look::field_text(w,field))?;
    let mut bytes=Vec::new();entry.source.write_to(&mut bytes).map_err(|e|e.to_string())?;
    let text=String::from_utf8(bytes).map_err(|e|e.to_string())?;let raw=Text::from(text.as_str());let m=Model::load(raw.clone())?;
    *s.borrow_mut()=Ok(m);*src.borrow_mut()=raw;Ok(())
   })();w.set(status,result.map_or_else(|e|e,|_|"Saved residue note".into()));w.set_always(refresh,0);
  });}
  let (s,sel)=(state.clone(),selected.clone());let pane=look::column(w,body,3.);
  w.effect(move|w|{
    w.get(refresh);let theta=f32::from(w.get(angle))*std::f32::consts::PI/6.;let pg=w.get(page);let msg=w.get(status);
    w.untrack(|w|{
     if !msg.is_empty(){look::paragraph(w,pane,look::SMALL,look::INK,&msg);}
     let binding=s.borrow();let m=match &*binding{Ok(m)=>m,Err(e)=>{look::paragraph(w,pane,look::BODY,look::INK,e);return;}};
     let sel_id=sel.borrow().clone();
     let plot=w.node(pane,NodeKind::Box,LayoutStyle{dir:Dir::Free,..Default::default()}.fixed(400.,160.).clip(),Visual::NONE);
     let (lo,hi)=m.bounds;let span=(0..3).map(|i|(hi[i]-lo[i]).abs()).fold(1f32,f32::max);let (sn,cs)=theta.sin_cos();
     let mut points=Vec::new();
     for i in (0..m.positions.len()).step_by(m.positions.len().div_ceil(256).max(1)){
      if m.flags[i]&MISSING_POSITION!=0{continue;}
      let p:[f32;3]=std::array::from_fn(|j|(m.positions[i][j]-(lo[j]+hi[j])/2.)/span);
      points.push((cs*p[2]-sn*p[0],i,200.+90.*(cs*p[0]+sn*p[2]),78.-90.*p[1]));
     }
     points.sort_by(|a,b|a.0.total_cmp(&b.0));
     for (_,i,x,y) in points{
      let k=&m.keys[i];let active=sel_id.as_ref()==Some(&k.residue);
      let n=w.node(plot,NodeKind::Box,LayoutStyle{free_pos:[x,y],..Default::default()}.fixed(8.,8.),Visual{radius:4.,fill:if active{look::ACCENT}else{look::INK},..Visual::NONE});
      let id=k.residue.clone();let sel=sel.clone();let label=format!("{} {} {} {} {}",id.chain,id.sequence,id.component,k.atom,k.alternate);
      look::make_button(w,n,Some(label.into()),move|w|{*sel.borrow_mut()=Some(id.clone());w.set_always(refresh,0);});
     }
     look::paragraph(w,pane,look::SMALL,look::MUTED,&format!("{} sites · view samples up to 256 positioned sites",m.keys.len()));
     if let Some(id)=sel_id{
      let start=m.keys.partition_point(|k|k.residue<id);let end=m.keys.partition_point(|k|k.residue<=id);
      if start==end{look::paragraph(w,pane,look::BODY,look::INK,"Selected residue has no observed sites; check the source sequence.");}
      for i in (start..end).take(20){let k=&m.keys[i];look::paragraph(w,pane,look::BODY,look::INK,&format!("{} {} {} · {} {} · {}",id.chain,id.sequence,id.component,k.atom,k.alternate,if m.flags[i]&MISSING_POSITION!=0{"missing coordinates".into()}else{format!("{:.3?} Å",m.positions[i])}));}
      if let Ok(entry)=read_mmcif(&m.source){if let Some(note)=entry.annotations().get(&id){look::paragraph(w,pane,look::BODY,look::INK,note);}}
     }
     let row=look::wrap_row(w,pane);
     for (chain,seq,component,seen) in m.sequence.iter().skip(pg*24).take(24){
      let id=ResidueId{chain:chain.clone(),sequence:*seq,insertion:String::new(),component:component.clone(),author_numbered:false};
      let sel=sel.clone();look::button(w,row,&format!("{chain} {seq} {component}{}",if *seen{""}else{" (missing)"}),move|w|{*sel.borrow_mut()=Some(id.clone());w.set_always(refresh,0);});
     }
     if m.sequence.len()>24{let pages=m.sequence.len().div_ceil(24);look::button(w,pane,"Next sequence page",move|w|w.set(page,(pg+1)%pages));}
    });
  });
 }));
}
