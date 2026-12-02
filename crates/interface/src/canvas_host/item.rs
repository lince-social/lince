//! Item controls' 3D placement and look for any element (parity round 3: the old Item controls'
//! depth readout and field, "Reset depth", "Depth −/+", "X/Y/Z −/+", "Rotate X/Y/Z" and
//! "Material and attached light"), on the scene worker with the Topology Castle's edits: the
//! element's placement is read from the saved scene (a flat workspace's Stage rows hold no
//! elevation, orientation or depth), changed as one undo group, and the accepted ops replayed on
//! the Stage and the 3D world. Its key is `lince_component_hosts::ItemPlacement`.
//!
//! - **Material:** the element's own material (its `3d.material` setting), made, changed or
//!   dropped (and removed from the workspace when nothing else names it).
//! - **Attached light:** the old Sand carried a light that moved with it; on the new core a light
//!   is a placement of its own, so the attached light is a light placement in the element's group
//!   (made with the group when the element has none), which every move, drag and turn carries.
use super::*;
use lince_content::{jobs::Poster,reactive::{RtExt,Signal},vocab::ItemId,world::World};
use lince_scene::{Content,Group,NewPlacement,Placement,PlacementValue as P,WorldPos,ZAt,spatial::*};
use lince_component_hosts::{ItemFacts,ItemPlacement,LightFacts,MaterialFacts,PlacementEdit};
use std::rc::Rc;

/// The old Item controls' default depth, and its limits.
pub(crate) const DEFAULT_DEPTH:f64=10.;
const MAX_DEPTH:f64=100_000.;
/// The old attached light: 120 units above the element's centre, 8,000 lm, reaching 1,000.
const LIGHT_OFFSET:[f64;3]=[0.,0.,120.];
fn default_light()->LightSpec{LightSpec{range:1_000.,intensity:8_000.,..LightSpec::default()}}
fn default_material(ws:Pid)->MaterialSpec{MaterialSpec{lit:true,..MaterialSpec::new(Pid::NIL,ws)}}

pub(crate) struct Request{item:ItemId,edit:Option<PlacementEdit>,poster:Poster,facts:Signal<Option<Arc<ItemFacts>>>,status:Signal<Arc<str>>}

/// Installs the key: reads and edits go to the scene worker.
pub(crate) fn install(w:&mut World,tx:tokio::sync::mpsc::Sender<super::topology::Job>){
    let (facts,status)=(w.signal(None),w.signal(Arc::<str>::from("")));
    let send=Rc::new(move|w:&mut World,item:ItemId,edit:Option<PlacementEdit>|{
        let req=Request{item,edit,poster:w.poster(),facts,status};
        if tx.try_send(super::topology::Job::Item(req)).is_err(){w.set(status,"The scene worker is unavailable.".into());}
    });
    let (read,edit)=(send.clone(),send);
    w.set_ext(Rc::new(ItemPlacement{read:Rc::new(move|w,item|read(w,item,None)),edit:Rc::new(move|w,item,e|edit(w,item,Some(e))),facts,status}));
}

pub(super) fn handle(host:&mut Host,req:Request){
    let result=(||{
        let (tx,rx)=mpsc::channel();
        if !host.adder.pids(vec![req.item],Box::new(move|p|{let _=tx.send(p);})){return Err("The canvas is closed.".to_owned());}
        let pid=host.await_reply(rx)?.first().copied().flatten().ok_or("This item is not saved.")?;
        let (_,version,scene)=host.read()?;
        if let Some(edit)=req.edit{
            let ops=edit_ops(&scene,pid,edit)?;
            if !ops.is_empty(){
                host.commit(version,ops,Vec::new(),&scene,Box::new(||true))?;
                let (_,_,scene)=host.read()?;
                return facts(&scene,pid,req.item);
            }
        }
        facts(&scene,pid,req.item)
    })();
    req.poster.post(move|w|{
        if !w.rt.signal_alive(req.facts.id){return;}
        match result{Ok(f)=>{w.set(req.facts,Some(Arc::new(f)));w.set(req.status,"".into());}Err(e)=>w.set(req.status,e.into())}
    });
}

fn material_of(s:&Scene,pid:Pid)->Option<&MaterialSpec>{
    match s.settings.get(&(pid,MATERIAL_KEY.into())){Some(Value::Pid(m))=>s.materials.get(m),_=>None}
}
/// The light placement in `p`'s group, with its record.
fn light_of<'a>(s:&'a Scene,p:&Placement)->Option<(&'a Placement,&'a LightSpec)>{
    let g=p.group?;
    s.placements.values().filter(|q|q.group==Some(g) && matches!(q.content,Content::Light)).find_map(|q|match s.spatial.get(&q.pid){Some(Spatial::Light(l))=>Some((q,l)),_=>None})
}

fn facts(s:&Scene,pid:Pid,item:ItemId)->Result<ItemFacts,String>{
    let p=s.placements.get(&pid).ok_or("Placement closed.")?;
    let material=material_of(s,pid).map(|m|MaterialFacts{lit:m.lit,texture:match m.texture{Texture::Plain=>"Plain",Texture::Grain=>"Grain",Texture::Tiles{..}=>"Tiles",Texture::Brushed=>"Brushed",Texture::Asset(_)=>"Asset"}.into(),
        colour:m.colour,repeat:m.repeat,roughness:m.roughness,metallic:m.metallic,emissive:m.emissive,cast_shadows:m.cast_shadows,receive_shadows:m.receive_shadows});
    let (at,lp)=(p.pos.to_units(),light_of(s,p));
    let light=lp.map(|(q,l)|{let o=q.pos.to_units();LightFacts{enabled:l.enabled,offset:[o[0]-at[0],o[1]-at[1],o[2]-at[2]],colour:l.colour,intensity:l.intensity,range:l.range,shadow:l.shadow}});
    Ok(ItemFacts{item,depth:f64::from(p.depth),material,light})
}

/// The ops that set `pid`'s material to `spec` (its own material, made when it has none or shares it).
fn set_material(s:&Scene,pid:Pid,mut spec:MaterialSpec,ws:Pid)->Result<Vec<SceneOp>,String>{
    spec.workspace=ws;
    if let Some(why)=spec.invalid(){return Err(why.into());}
    let current=s.settings.get(&(pid,MATERIAL_KEY.into())).and_then(|v|if let Value::Pid(id)=v{Some(*id)}else{None});
    spec.pid=current.filter(|id|s.settings.iter().all(|((other,k),v)|*other==pid || k.as_ref()!=MATERIAL_KEY || v!=&Value::Pid(*id))).unwrap_or_else(Pid::generate);
    let m=spec.pid;
    Ok(vec![SceneOp::SetMaterial(Box::new(spec)),SceneOp::Setting{pid,key:MATERIAL_KEY.into(),value:Some(Value::Pid(m))}])
}

fn edit_ops(s:&Scene,pid:Pid,edit:PlacementEdit)->Result<Vec<SceneOp>,String>{
    let p=s.placements.get(&pid).ok_or("Placement closed.")?;
    let ws=p.workspace;
    let members:Vec<&Placement>=match p.group{Some(g)=>s.placements.values().filter(|q|q.group==Some(g) && q.pin.is_none()).collect(),None=>vec![p]};
    let depth=|d:f64|->Result<Vec<SceneOp>,String>{
        if !(d.is_finite() && (1.0..=MAX_DEPTH).contains(&d)){return Err("Depth must be between 1 and 100000.".into());}
        Ok(vec![SceneOp::SetPlacement{pid,value:P::Depth(d as f32)}])
    };
    let material=material_of(s,pid).cloned();
    let edited=|f:&dyn Fn(&mut MaterialSpec)|{let mut m=material.clone().unwrap_or_else(||default_material(ws));f(&mut m);set_material(s,pid,m,ws)};
    let light=light_of(s,p);
    let set_light=|spec:LightSpec|->Result<Vec<SceneOp>,String>{
        if let Some(why)=spec.invalid(){return Err(why.into());}
        let (q,_)=light.ok_or("Enable the attached light first.")?;
        Ok(vec![SceneOp::SetSpatial{pid:q.pid,spatial:Some(Box::new(Spatial::Light(spec)))}])
    };
    match edit {
        PlacementEdit::Depth(d)=>depth(d),
        PlacementEdit::DepthStep(by)=>depth((f64::from(p.depth)+by).clamp(1.,MAX_DEPTH)),
        PlacementEdit::DepthReset=>depth(DEFAULT_DEPTH),
        PlacementEdit::Move(by)=>{
            if !by.iter().all(|v|v.is_finite()){return Err("Enter a finite move.".into());}
            Ok(members.iter().map(|q|{let a=q.pos.to_units();SceneOp::SetPlacement{pid:q.pid,value:P::Pos(WorldPos::from_units([a[0]+by[0],a[1]+by[1],a[2]+by[2]]))}}).collect())
        }
        PlacementEdit::Rotate(axis,angle)=>{
            let axis=[glam::DVec3::X,glam::DVec3::Y,glam::DVec3::Z].get(axis).copied().ok_or("Choose an axis.")?;
            let turn=glam::DQuat::from_axis_angle(axis,angle);
            // Around the members' middle, as the old group turned about its own pose.
            let middle=members.iter().map(|q|glam::DVec3::from_array(q.pos.to_units())).sum::<glam::DVec3>()/members.len().max(1) as f64;
            let mut ops=Vec::new();
            for q in &members {
                let at=middle+turn*(glam::DVec3::from_array(q.pos.to_units())-middle);
                let orient=(turn*glam::DQuat::from_array(q.orientation.unwrap_or(lince_scene::IDENTITY).map(f64::from))).normalize();
                if members.len()>1 {ops.push(SceneOp::SetPlacement{pid:q.pid,value:P::Pos(WorldPos::from_units(at.to_array()))});}
                ops.push(SceneOp::SetPlacement{pid:q.pid,value:P::Orientation(Some(orient.to_array().map(|a|a as f32)))});
            }
            Ok(ops)
        }
        PlacementEdit::EnableMaterial|PlacementEdit::ResetMaterial=>set_material(s,pid,default_material(ws),ws),
        PlacementEdit::DisableMaterial=>{
            let Some(m)=material else{return Ok(Vec::new())};
            let mut ops=vec![SceneOp::Setting{pid,key:MATERIAL_KEY.into(),value:None}];
            if s.settings.iter().all(|((other,k),v)|*other==pid || k.as_ref()!=MATERIAL_KEY || v!=&Value::Pid(m.pid)){ops.push(SceneOp::RemoveMaterial(m.pid));}
            Ok(ops)
        }
        PlacementEdit::ToggleLit=>edited(&|m|m.lit=!m.lit),
        PlacementEdit::NextTexture=>edited(&|m|m.texture=match m.texture{Texture::Plain=>Texture::Grain,Texture::Grain=>Texture::Tiles{grout:0.05},Texture::Tiles{..}=>Texture::Brushed,_=>Texture::Plain}),
        PlacementEdit::ToggleCast=>edited(&|m|m.cast_shadows=!m.cast_shadows),
        PlacementEdit::ToggleReceive=>edited(&|m|m.receive_shadows=!m.receive_shadows),
        PlacementEdit::EnableLight=>{
            if let Some((_,l))=light{return set_light(LightSpec{enabled:true,..l.clone()});}
            // A light of its own beside the element, in its group: it follows the element.
            let (light,a)=(Pid::generate(),p.pos.to_units());
            let mut q=Placement::new(light,ws,Content::Light,WorldPos::from_units([a[0]+LIGHT_OFFSET[0],a[1]+LIGHT_OFFSET[1],a[2]+LIGHT_OFFSET[2]]),[36.,36.]);
            q.summary.title="Light".into();
            let mut ops=Vec::new();
            let group=match p.group{Some(g)=>g,None=>{let g=Pid::generate();ops.push(SceneOp::AddGroup{group:Box::new(Group{pid:g,parent:None,name:None,orientation:None}),settings:Vec::new()});ops.push(SceneOp::SetPlacement{pid,value:P::Group(Some(g))});g}};
            ops.push(SceneOp::AddPlacement(Box::new(NewPlacement{placement:q,area:None,settings:Vec::new(),at:ZAt::Top})));
            ops.push(SceneOp::SetSpatial{pid:light,spatial:Some(Box::new(Spatial::Light(default_light())))});
            ops.push(SceneOp::SetPlacement{pid:light,value:P::Group(Some(group))});
            Ok(ops)
        }
        PlacementEdit::DisableLight=>match light{Some((_,l))=>set_light(LightSpec{enabled:false,..l.clone()}),None=>Ok(Vec::new())},
        PlacementEdit::ResetLight=>{
            let (q,_)=light.ok_or("Enable the attached light first.")?;
            let a=p.pos.to_units();
            let mut ops=set_light(default_light())?;
            ops.push(SceneOp::SetPlacement{pid:q.pid,value:P::Pos(WorldPos::from_units([a[0]+LIGHT_OFFSET[0],a[1]+LIGHT_OFFSET[1],a[2]+LIGHT_OFFSET[2]]))});
            Ok(ops)
        }
        PlacementEdit::NextShadow=>{
            let (_,l)=light.ok_or("Enable the attached light first.")?;
            set_light(LightSpec{shadow:match l.shadow{None=>Some(256),Some(256)=>Some(512),Some(512)=>Some(1024),_=>None},..l.clone()})
        }
        PlacementEdit::Fields(f)=>{
            let limits="Settings exceed the limits shown beside the fields; nothing was applied.";
            let mut ops=Vec::new();
            if let Some(m)=material.clone(){
                let m=MaterialSpec{colour:f.colour,repeat:f.repeat,roughness:f.roughness,metallic:f.metallic,emissive:f.emissive,..m};
                if m.invalid().is_some(){return Err(limits.into());}
                ops.extend(set_material(s,pid,m,ws)?);
            }
            if let Some((q,l))=light{
                let spec=LightSpec{colour:f.light_colour,intensity:f.light_intensity,range:f.light_range,..l.clone()};
                if spec.invalid().is_some() || !f.light_offset.iter().all(|v|v.is_finite() && v.abs()<=MAX_DEPTH){return Err(limits.into());}
                let a=p.pos.to_units();
                ops.push(SceneOp::SetSpatial{pid:q.pid,spatial:Some(Box::new(Spatial::Light(spec)))});
                ops.push(SceneOp::SetPlacement{pid:q.pid,value:P::Pos(WorldPos::from_units([a[0]+f.light_offset[0],a[1]+f.light_offset[1],a[2]+f.light_offset[2]]))});
            }
            Ok(ops)
        }
    }
}
