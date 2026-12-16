//! Named arguments for the canvas owners. The placement worker resolves
//! stable IDs against the journal and applies the same operations as the
//! editors. A drawing is one complete gesture, with no ambient pointer state.
use super::*;
use schemars::JsonSchema;
use serde::Deserialize;

/// Desktop grants bind the exact subject independently of action arguments.
/// A board, workspace or editor grant cannot authorize global history.
pub(crate) const HISTORY:&str="global-scene-history";

#[derive(Clone,Deserialize,JsonSchema)]
#[serde(tag="op",rename_all="kebab-case",deny_unknown_fields)]
pub(crate) enum Board {
    Arrange,
    Source {organ:Option<String>},
}

#[derive(Clone,Deserialize,JsonSchema)]
#[serde(rename_all="kebab-case")]
pub(crate) enum Role {Content,Floor,Wall,Desk,Computer}

#[derive(Clone,Deserialize,JsonSchema)]
#[serde(tag="kind",rename_all="kebab-case",deny_unknown_fields)]
pub(crate) enum Pattern {Plain,Grain,Tiles{grout:f32},Brushed,Asset{id:String}}

#[derive(Clone,Deserialize,JsonSchema)]
#[serde(tag="kind",rename_all="kebab-case",deny_unknown_fields)]
pub(crate) enum Lamp {Point,Directional,Spot{inner:f32,outer:f32}}

#[derive(Clone,Deserialize,JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct Measurement {
    pub material:String, pub source:String, pub conditions:String,
    pub mass_g:f64, pub sigma_g:f64, pub volume_cm3:f64, pub sigma_cm3:f64, pub correlation:f64,
}

#[derive(Clone,Deserialize,JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct Draft {
    pub site:String, pub occupancy:String, pub cell:String,
    pub material:String, pub conditions:String,
}

#[derive(Clone,Deserialize,JsonSchema)]
#[serde(tag="step",rename_all="kebab-case",deny_unknown_fields)]
pub(crate) enum Density {
    Edit{draft:Draft},
    Review{generation:String,draft:Draft},
    Exit{generation:String},
    Adopt,
    Discard,
}

#[derive(Clone,Deserialize,JsonSchema)]
#[serde(tag="op",rename_all="kebab-case",deny_unknown_fields)]
pub(crate) enum Topology {
    CollectVariants,
    MeshCopies {targets:Vec<String>,permille:u32,rgb:Option<u32>},
    Read {offset:Option<usize>},
    Undo {editor:String,redo:bool},
    Doorway {wall:String,left:f64,right:f64,lintel:f64},
    View {working_plane:f64,selection_depth:f64},
    Room {id:Option<String>,name:String,at:[f64;3],rotation:[f32;4],ambient:[f32;4]},
    Member {room:Option<String>,item:String,role:Role},
    Proxy {room:String,role:Role},
    Record {room:String,uid:String,at:[f64;3]},
    Bulk {item:String,chosen:Measurement,comparison:Option<Measurement>},
    Material {item:String,lit:bool,colour:[f32;4],texture:Pattern,pattern_colour:[f32;4],
        repeat:f32,roughness:f32,metallic:f32,emissive:f32,cast_shadows:bool,receive_shadows:bool,cutout:bool},
    Light {id:Option<String>,lamp:Lamp,at:[f64;3],dir:[f32;3],colour:[f32;3],intensity:f32,
        range:f32,shadow:Option<u32>,enabled:bool},
    Terrain {id:Option<String>,effect:nucleus::terrain::TopologyEffect,center:[f64;2]},
    DerivedDensity {item:String,change:Density},
    DeleteTerrain {id:String},
}

#[derive(Deserialize,JsonSchema)]
#[serde(tag="op",rename_all="kebab-case",deny_unknown_fields)]
enum Drawing {
    Square {start:[f32;2],end:[f32;2]},
    Circle {start:[f32;2],end:[f32;2]},
    Drawn {points:Vec<[f32;2]>},
}

pub(super) fn describe()->Value {
    json!({
        "board-arrangement":schemars::schema_for!(Board),
        "topology":schemars::schema_for!(Topology),
        "area-drawing":schemars::schema_for!(Drawing),
        "history_address":"Undo and redo affect the newest action in the entire scene history, including other workspaces. Give topology/undo the separate global-scene-history subject and the active Topology placement UID in editor. A placement grant cannot undo history.",
        "canvas_address":"Board or Topology placement UID in the active local workspace. Use topology/read to list the next 64 objects per category. Continue with next_offset while the version is unchanged. For area-drawing use the active workspace UID and logical pixel offsets from the centre of the view."
    })
}

pub(crate) enum Edit { Board(Board), Topology(Topology) }

pub(super) fn placement<'a>(call:&'a Call,edit:&'a Edit)->Result<&'a str,String>{
    if let Edit::Topology(Topology::Undo{editor,..})=edit {
        if call.subject!=HISTORY {
            return Err("Undo requires a grant for the whole scene history".into());
        }
        return Ok(editor);
    }
    Ok(&call.subject)
}

pub(super) fn invoke(call:&Call)->Result<Edit,String> {
    use preferences::argument;
    if matches!(call.member.as_str(),"board-arrangement/arrange"|"topology/collect-variants")
        && !call.args.is_null() && call.args!=json!({}) {
        return Err("This canvas action takes no arguments".into());
    }
    match call.member.split_once('/').map(|s|s.0) {
        Some("board-arrangement")=>argument(call).map(Edit::Board),
        Some("topology")=>argument(call).map(Edit::Topology),
        _=>Err("Choose a board or Topology operation".into()),
    }
}

pub(super) fn draw(w:&mut World,call:&Call,apply:bool)->Result<Value,String>{
    use lince_workspace::areas::{Areas,Tool};
    let ws=crate::workspace::active(w).ok_or("Select a saved workspace")?;
    let areas=w.ext::<Areas>().ok_or("Open the drawing surface")?;
    if !call.part.is_empty() || w.gated() || w.has_live_modal() || call.subject!=ws.ulid()
        || crate::workspace::pid_of_stage(w,areas.shown())!=Some(ws) {
        return Err("Choose the active unlocked canvas".into());
    }
    let (tool,points)=match preferences::argument::<Drawing>(call)? {
        Drawing::Square{start,end}=>(Tool::Square,vec![start,end]),
        Drawing::Circle{start,end}=>(Tool::Circle,vec![start,end]),
        Drawing::Drawn{points}=>(Tool::Drawn,points),
    };
    if points.len()>lince_workspace::areas::MAX_POINTS || !points.iter().flatten().all(|x|x.is_finite()) {
        return Err("Supply at most 128 finite drawing points".into());
    }
    let zoom=areas.zoom();
    let area=crate::area_draw::finished(tool,&points,[0.,0.],zoom)?;
    let guard=nucleus::json::sha256_hex(&(call,zoom,areas.shown(),area.at,area.size))
        .map_err(|e|e.to_string())?;
    let (at,size)=(area.at,area.size);
    if apply && !areas.create(w,area) {
        return Err("The Area editor declined the drawing".into());
    }
    Ok(json!({"review":true,"guard":guard,"queued":apply,"workspace":ws.ulid(),"at":at,"size":size}))
}
