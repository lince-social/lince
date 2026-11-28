//! A Kanban blueprint names its source and seven column regions. Region keys
//! belong to the board item, so duplicating a blueprint never shares live Areas.
use super::*;
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Blueprint{board:Board,areas:Vec<Region>}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Board{source:String,columns:Vec<Column>}
#[derive(Deserialize)]
struct Column{area:String}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Region{id:String,geometry:api::Geometry,spatial:api::Spatial,settings:BTreeMap<String,serde_json::Value>,layout:Option<serde_json::Value>}

pub(super) fn regions(raw:&str,size:[f32;2])->Result<Option<Vec<lince_wire::AreaDef>>,String>{
    if raw.trim()=="{}" {return Ok(None);}
    let data:Blueprint=serde_json::from_str(raw).map_err(|e|e.to_string())?;
    if data.board.columns.len()!=7 || data.areas.len()!=8 {return Err("A Kanban blueprint needs a source and its seven columns.".into());}
    let ids=std::iter::once(data.board.source).chain(data.board.columns.into_iter().map(|c|c.area));
    let mut by_id:BTreeMap<_,_>=data.areas.into_iter().map(|r|(r.id.clone(),r)).collect();
    let mut areas=Vec::new();
    for (key,id) in ids.enumerate(){
        if !lince_scene::spatial::is_asset_id(&id){return Err("Use a distinct 32-hex identity for every board region.".into());}
        let r=by_id.remove(&id).ok_or("Duplicate or missing Kanban region.")?;
        r.geometry.validate()?;
        if r.layout.is_some() || r.spatial.elevation!=0. || r.spatial.rotation!=[0.,0.,0.,1.]{return Err("Board regions use their owner's plane and explicit local rectangles.".into());}
        let sz=r.geometry.size.map(|x|x as f32);
        let (mut a,settings,_)=factories::area::decode(Pid::NIL,sz,&r.settings)?;
        a.enabled=false;
        let spec=crate::areas::from_saved("Kanban",sz,Some(&a),&settings);
        if !spec.filter.is_empty(){return Err("Use the board's source Protein for its region membership.".into());}
        let mut def=crate::areas::def(&spec,sz,None);def.key=key as u32;
        def.rect=[size[0]*0.5+r.geometry.position[0] as f32-sz[0]*0.5,size[1]*0.5+r.geometry.position[1] as f32-sz[1]*0.5,sz[0],sz[1]];
        areas.push(def);
    }
    Ok(Some(areas))
}
pub(crate) fn declare(w:&mut lince_content::world::World,item:lince_wire::ItemId,n:&NewItem)->bool{
    if !matches!(&n.placement.content,lince_scene::Content::Native{kind} if kind.as_ref()=="kanban"){return false;}
    let raw=n.settings.iter().find_map(|(k,v)|match v{Value::Text(s) if k.as_ref()=="kanban.blueprint"=>Some(s.as_ref()),_=>None});
    if raw.is_none() && !n.settings.iter().any(|(k,v)|k.as_ref()=="kanban.authored" && v==&Value::Bool(true)){return false;}
    let Ok(regions)=regions(raw.unwrap_or("{}"),n.placement.natural)else{return false};
    let regions=regions.unwrap_or_default();
    let Some(placing)=w.ext::<crate::store::Placing>()else{return false};
    let def=crate::tool_settings::kanban_def(&n.settings,w.own_sub());
    let (build,bind)=lince_components::kanban::blueprint_parts(def,placing.tools.kanbans.clone(),Some(regions.into()));
    w.add_bound_item(item,&n.placement.summary.title,build,bind);
    let tools=placing.tools.clone();
    crate::saving::watch(w,item,n.placement.pid,&n.settings,std::rc::Rc::new(move|w,item|tools.settings(w,item).map_or_else(Vec::new,|k|crate::tool_settings::settings_of(&k,crate::store::EDITOR_SOURCE))));
    true
}
