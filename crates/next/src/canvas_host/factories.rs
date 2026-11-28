use super::*;
use lince_scene::{Content,Placement};
use nucleus::component::{self,ComponentState};
use serde_json::{Value as Json,json};
use std::collections::BTreeMap;

fn slug(kind:&str)->String {
    match kind {
        "files.document"=>"document","files.explorer"=>"explorer","ide.castle"=>"ide",
        "boards.assertions"=>"assertion","media.recorder"=>"recorder","spaces.drawing"=>"drawing",
        "spaces.simulation"=>"simulation","spaces.shader"=>"shader","spaces.map"=>"map",
        _=>return kind.replace('.',"--"),
    }.into()
}

fn keys(kind:&str)->&'static [&'static str] {
    match kind {
        "boards.calendar"=>&["calendar.year","calendar.month","calendar.zone"],
        "todo"=>&["todo.protein","todo.show-ids"],
        "kanban"=>&["kanban.query","state"],
        "sands.square"=>&["sand.name","sand.event","sand.toggles","sand.hover"],
        "sands.text"|"sands.editable"=>&["sand.areas"],
        "spaces.drawing"=>&["drawing.state"],
        _=>&[],
    }
}

fn schema(kind:&str)->BTreeMap<String,api::Setting> {
    keys(kind).iter().map(|key|((*key).into(),match *key {
        "calendar.year"=>api::Setting::Integer{default:2000,min:1,max:9999},
        "calendar.month"=>api::Setting::Integer{default:1,min:1,max:12},
        "todo.show-ids"|"sand.hover"=>api::Setting::Boolean{default:false},
        _=>api::Setting::Text{default:String::new(),max_bytes:65536},
    })).collect()
}

pub(super) fn registry()->Vec<api::Descriptor> {
    let mut out:Vec<_>=crate::store::KINDS.iter().filter(|e|e.kind!=crate::records::RELATION).map(|e|api::Descriptor {
        kind:slug(e.kind),name:e.name.into(),description:e.description.into(),settings:schema(e.kind),
        max_bindings:if matches!(e.kind,crate::records::CASTLE|crate::records::PROTEIN|crate::spaces::tools::SHADER){1}else{0},
        placeable:true,configurable:true,composable:false,unavailable_reason:None,
    }).collect();
    for (kind,name) in [("area","Area"),("import","Imported resource"),("surface","Canvas placement")] {
        let settings=match kind {
            "area"=>BTreeMap::from([
                ("configuration".into(),api::Setting::Text{default:"{}".into(),max_bytes:65536}),
                ("activate".into(),api::Setting::Boolean{default:false}),
            ]),
            "import"=>BTreeMap::from([
                ("asset".into(),api::Setting::Text{default:String::new(),max_bytes:32}),
                ("splat".into(),api::Setting::Boolean{default:false}),
            ]),
            _=>BTreeMap::new(),
        };
        out.push(api::Descriptor{kind:kind.into(),name:name.into(),description:name.into(),settings,
            max_bindings:0,placeable:kind!="surface",configurable:kind!="surface",composable:false,
            unavailable_reason:(kind=="surface").then(||"This placement is managed by its owner.".into())});
    }
    out.sort_by(|a,b|a.kind.cmp(&b.kind));
    out.dedup_by(|a,b|a.kind==b.kind);
    out
}

fn native(kind:&str,settings:BTreeMap<String,Json>,bindings:Vec<String>)->api::Component {
    api::Component::Native{kind:kind.into(),settings,bindings}
}

pub(super) fn capture(s:&Scene,p:&Placement)->Result<api::Component,String>{
    if let Some(encoded)=setting(s,p.pid,COMPONENT) {
        let component:api::Component=serde_json::from_str(encoded).map_err(|e|e.to_string())?;
        if !matches!(component,api::Component::Native{..}) {return Ok(component);}
    }
    let value=match &p.content {
        Content::Record{record,..}|Content::Member{record,..} if nucleus::valid_uid(record,"r") =>
            api::Component::Builtin{state:ComponentState::Record{record:record.to_string(),mode:Default::default(),start_call:None}},
        Content::Native{kind} if crate::store::KINDS.iter().any(|e| e.kind==&**kind) => {
            if &**kind=="composition" && let Some(body)=setting(s,p.pid,crate::store::COMPOSITION_BODY)
                && let Ok(doc)=component::Document::decode(body) {
                return Ok(api::Component::Builtin{state:ComponentState::Composition{composition:doc.composition}});
            }
            let settings=keys(kind).iter().filter_map(|&key| {
                let saved_key=if key=="state" && kind.as_ref()=="kanban"{"kanban.blueprint"}else{key};
                let val=match s.settings.get(&(p.pid,saved_key.into()))? {
                    Value::Text(t) if t.len()<=65536=>json!(t.as_ref()),Value::Bool(b)=>json!(b),Value::Int(n)=>json!(n),_=>return None,
                };
                Some((key.to_owned(),val))
            }).collect();
            let binding=if matches!(&**kind,crate::records::CASTLE|crate::records::PROTEIN|crate::spaces::tools::SHADER) {
                setting(s,p.pid,"record.uid").filter(|u|nucleus::valid_uid(u,"r")).map(str::to_owned).into_iter().collect()
            } else {Vec::new()};
            native(&slug(kind),settings,binding)
        }
        Content::Area if matches!(s.settings.get(&(p.pid,crate::areas::DRAWN.into())),Some(Value::Bool(true)))=>area::capture(s,p)?,
        Content::Model{source}|Content::Splat{source} if lince_scene::spatial::is_asset_id(source)=>
            native("import",BTreeMap::from([("asset".into(),json!(source.as_ref())),("splat".into(),json!(matches!(p.content,Content::Splat{..})))]),Vec::new()),
        _=>native("surface",Default::default(),Vec::new()),
    };
    Ok(value)
}

pub(super) fn build(component:&api::Component,pid:Pid,ws:Pid,g:&api::Geometry)->Result<NewItem,String>{
    let mut p=Placement::new(pid,ws,Content::Empty,lince_scene::WorldPos::from_units([g.position[0],g.position[1],0.]),g.size.map(|n|n as f32));
    let mut area=None;
    let mut settings=Vec::new();
    match component {
        api::Component::Authored{base,..} if matches!(base.as_ref(),api::Component::Native{..})=>{
            let mut item=build(base,pid,ws,g)?;
            item.settings.retain(|(k,_)|k.as_ref()!=COMPONENT);
            p=item.placement;settings=item.settings;area=item.area;
        }
        api::Component::Native{kind,settings:fields,bindings:_} if kind=="area"=>{
            let (a,options,name)=area::decode(pid,p.natural,fields)?;
            p.content=Content::Area;p.summary.title=name.into();area=Some(a);settings=options;
        }
        api::Component::Native{kind,settings:fields,..} if kind=="import"=>{
            let id=fields.get("asset").and_then(Json::as_str).filter(|s|lince_scene::spatial::is_asset_id(s)).ok_or("Choose an existing local asset package.")?;
            p.content=if fields.get("splat")==Some(&Json::Bool(true)){Content::Splat{source:id.into()}}else{Content::Model{source:id.into()}};
            p.summary.title="Imported resource".into();
        }
        api::Component::Native{kind,settings:fields,bindings}=>{
            let e=crate::store::KINDS.iter().find(|e|slug(e.kind)==*kind).ok_or("This component has no native factory.")?;
            p.content=Content::Native{kind:e.kind.into()};p.summary.title=e.name.into();
            settings=crate::store::starting_settings(e.kind);
            for (key,val) in fields {
                if !keys(e.kind).contains(&key.as_str()){return Err("Unknown native component setting.".into());}
                let key=if e.kind=="kanban" && key=="state" {
                    kanban::regions(val.as_str().ok_or("Expected a Kanban blueprint.")?,p.natural)?;
                    "kanban.blueprint"
                }else{key.as_str()};
                let value=match val {
                    Json::String(t)=>Value::Text(t.as_str().into()), Json::Bool(b)=>Value::Bool(*b),
                    Json::Number(n)=>Value::Int(n.as_i64().ok_or("Expected an integer setting.")?),_=>return Err("Expected a scalar setting.".into()),
                };
                settings.retain(|(k,_)|k.as_ref()!=key);
                settings.push((key.into(),value));
            }
            if let Some(uid)=bindings.first(){settings.push(("record.uid".into(),Value::Text(uid.as_str().into())));}
        }
        _=>{
            let composition=super::authoring::composition(component,g)?;
            let name=composition.name.clone();
            let body=component::Document::encode(composition).map_err(|e|e.to_string())?;
            lince_components::composition::decode(&body)?;
            p.content=Content::Native{kind:balloon::KIND.into()};p.summary.title=name.into();
            settings.push((crate::store::COMPOSITION_BODY.into(),Value::Text(body.into())));
        }
    }
    let encoded=serde_json::to_string(component).map_err(|e|e.to_string())?;
    settings.push((COMPONENT.into(),Value::Text(encoded.into())));
    Ok(NewItem{placement:p,area,settings})
}

pub(super) mod area {
    use super::*;
    use crate::areas::*;
    use lince_scene::{Area,Reach,Shape};

    pub fn capture(s:&Scene,p:&Placement)->Result<api::Component,String>{
        let a=s.areas.get(&p.pid).ok_or("Area record missing.")?;
        let shape=match &a.shape {Shape::Box=>json!("box"),Shape::Ellipse=>json!("ellipse"),Shape::Polygon(x)=>json!({"polygon":x.as_ref()}),Shape::Freehand(x)=>json!({"freehand":x.as_ref()})};
        let reach=match a.reach {Reach::Unlimited=>json!("unlimited"),Reach::Square{radius}=>json!({"square":radius}),Reach::Shape{radius}=>json!({"shape":radius})};
        let mut config=json!({"shape":shape,"reach":reach,"depth":a.depth,"right_edge_outside":a.right_edge_outside});
        for (key,value) in s.settings_of(p.pid).filter(|(k,_)|[NAME,FORCE,TARGET,SORT,SCALE,IMMUNITY,FILTER].contains(&k.as_ref())) {
            config[key.as_ref()]=match value {Value::Text(t)=>json!(t.as_ref()),Value::Float(n)=>json!(n),Value::Int(n)=>json!(n),
                Value::List(l)=>json!(l.iter().filter_map(|v|if let Value::Float(f)=v{Some(f)}else{None}).collect::<Vec<_>>()),_=>continue};
        }
        Ok(native("area",BTreeMap::from([("activate".into(),json!(a.enabled)),("configuration".into(),json!(config.to_string()))]),Vec::new()))
    }

    pub fn decode(pid:Pid,size:[f32;2],fields:&BTreeMap<String,Json>)->Result<(Area,Vec<(Text,Value)>,String),String>{
        let cfg:Json=serde_json::from_str(fields.get("configuration").and_then(Json::as_str).unwrap_or("{}")).map_err(|e|e.to_string())?;
        let mut a=Area::new(pid);
        a.enabled=fields.get("activate").and_then(Json::as_bool).unwrap_or(false);
        let mut options=vec![(DRAWN.into(),Value::Bool(true))];
        for (k,v) in cfg.as_object().ok_or("Expected Area configuration object.")? {
            match k.as_str() {
                "shape"=>a.shape=if v=="box"{Shape::Box}else if v=="ellipse"{Shape::Ellipse}else{
                    let points:Vec<[f32;2]>=serde_json::from_value(v.get("polygon").or_else(||v.get("freehand")).ok_or("Unknown Area shape.")?.clone()).map_err(|e|e.to_string())?;
                    if points.len()<3 || points.len()>128 || points.iter().flatten().any(|n|!n.is_finite()){return Err("Invalid Area outline.".into());}
                    if v.get("polygon").is_some(){Shape::Polygon(points.into())}else{Shape::Freehand(points.into())}
                },
                "reach"=>a.reach=if v=="unlimited"{Reach::Unlimited}else{
                    let radius=v.get("square").or_else(||v.get("shape")).and_then(Json::as_f64).filter(|n|n.is_finite() && *n>=0.).ok_or("Invalid reach radius.")? as f32;
                    if v.get("square").is_some(){Reach::Square{radius}}else{Reach::Shape{radius}}
                },
                "depth"=>a.depth=serde_json::from_value(v.clone()).map_err(|e|e.to_string())?,
                "right_edge_outside"=>a.right_edge_outside=v.as_bool().ok_or("Expected edge exclusion flag.")?,
                NAME|FORCE|SORT|IMMUNITY|FILTER=>options.push((k.as_str().into(),Value::Text(v.as_str().ok_or("Expected Area text.")?.into()))),
                SCALE=>options.push((k.as_str().into(),Value::Float(v.as_f64().ok_or("Expected Area scale.")?))),
                TARGET=>{let xy:[f64;2]=serde_json::from_value(v.clone()).map_err(|e|e.to_string())?;options.push((k.as_str().into(),Value::List(xy.map(Value::Float).into())));}
                _=>return Err(format!("Unknown or owned Area field {k}.")),
            }
        }
        let spec=from_saved("Area",size,Some(&a),&options);
        Ok((a,options,spec.name.to_string()))
    }
}
