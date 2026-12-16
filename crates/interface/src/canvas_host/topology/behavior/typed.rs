//! Convert a Desktop request to a native Topology edit. IDs in public
//! requests are saved UIDs. Never accept process addresses or raw integers.
use super::super::{Op,Pid,RoomRole,Scene,derived_density::Change};
use crate::geist::canvas::{Density,Draft,Lamp,Measurement,Pattern,Role,Topology};
use lince_scene::spatial::{LightSpec,LightKind,Texture,MaterialSpec};
use lince_specimen::properties::bulk;

fn uid(id:String)->Result<Pid,String>{
    Pid::from_ulid(&id).ok_or_else(||"Choose a saved object UID".into())
}

fn role(value:Role)->RoomRole {
    match value {
        Role::Content=>RoomRole::Content,
        Role::Floor=>RoomRole::Floor,
        Role::Wall=>RoomRole::Wall,
        Role::Desk=>RoomRole::Desk,
        Role::Computer=>RoomRole::Computer,
    }
}

fn measurement(m:Measurement)->bulk::Measurement {
    bulk::Measurement{
        material:m.material,source:m.source,conditions:m.conditions,
        mass_g:m.mass_g,sigma_g:m.sigma_g,volume_cm3:m.volume_cm3,
        sigma_cm3:m.sigma_cm3,correlation:m.correlation,
    }
}

fn fields(d:Draft)->Change {
    Change::Edit {
        site:d.site,occupancy:d.occupancy,cell:d.cell,
        material:d.material,conditions:d.conditions,
    }
}

fn density(d:Density)->Result<Change,String>{
    Ok(match d{
        Density::Edit{draft}=>fields(draft),
        Density::Review{generation,draft}=>Change::Review{
            generation:uid(generation)?,draft:Box::new(fields(draft)),
        },
        Density::Exit{generation}=>Change::Exit(uid(generation)?),
        Density::Adopt=>Change::Adopt,
        Density::Discard=>Change::Discard,
    })
}

pub(super) fn topology(scene:&Scene,ws:Pid,edit:Topology)->Result<Op,String>{
    Ok(match edit {
        Topology::CollectVariants=>Op::CollectVariants,
        Topology::MeshCopies{targets,permille,rgb}=>Op::MeshCopies{
            targets:targets.into_iter().map(uid).collect::<Result<_,_>>()?,permille,rgb,
        },
        Topology::Read{..}=>Op::Read,
        Topology::Undo{redo,..}=>Op::Undo(redo),
        Topology::Doorway{wall,left,right,lintel}=>Op::Doorway{
            wall:uid(wall)?,target:nucleus::canvas::room::opening::Opening{left,right,lintel},
        },
        Topology::View{working_plane,selection_depth}=>Op::View(working_plane,selection_depth),
        Topology::Room{id,name,at,rotation,ambient}=>Op::Room{
            id:id.map(uid).transpose()?,name,at,rotation,ambient,
        },
        Topology::Member{room,item,role:r}=>Op::Member{
            room:room.map(uid).transpose()?,item:uid(item)?,role:role(r),
        },
        Topology::Proxy{room,role:r}=>Op::Proxy{room:uid(room)?,role:role(r)},
        Topology::Record{room,uid:record,at}=>Op::Record{room:uid(room)?,uid:record,at},
        Topology::Bulk{item,chosen,comparison}=>Op::Bulk(uid(item)?,bulk::Assignment{
            chosen:measurement(chosen),comparison:comparison.map(measurement),
        }),
        Topology::Material{item,lit,colour,texture,pattern_colour,repeat,roughness,metallic,
            emissive,cast_shadows,receive_shadows,cutout}=>{
            let texture=match texture {
                Pattern::Plain=>Texture::Plain,
                Pattern::Grain=>Texture::Grain,
                Pattern::Tiles{grout}=>Texture::Tiles{grout},
                Pattern::Brushed=>Texture::Brushed,
                Pattern::Asset{id}=>{
                    if !scene.materials.values().any(|m| m.workspace==ws &&
                        matches!(&m.texture,Texture::Asset(key) if **key==*id)) {
                        return Err("Import this texture with the file picker first".into());
                    }
                    Texture::Asset(id.into())
                }
            };
            Op::Material{item:uid(item)?,spec:MaterialSpec{
                pid:Pid::NIL,workspace:ws,lit,colour,texture,pattern_colour,repeat,
                roughness,metallic,emissive,cast_shadows,receive_shadows,cutout,
            }}
        }
        Topology::Light{id,lamp,at,dir,colour,intensity,range,shadow,enabled}=>{
            let kind=match lamp {
                Lamp::Point=>LightKind::Point,
                Lamp::Directional=>LightKind::Directional,
                Lamp::Spot{inner,outer}=>LightKind::Spot{inner,outer},
            };
            Op::Light{id:id.map(uid).transpose()?,at,
                spec:LightSpec{kind,dir,colour,intensity,range,shadow,enabled}}
        }
        Topology::Terrain{id,effect,center}=>Op::Terrain{id:id.map(uid).transpose()?,effect,center},
        Topology::DerivedDensity{item,change}=>Op::DerivedDensity(uid(item)?,density(change)?),
        Topology::DeleteTerrain{id}=>Op::DeleteTerrain(uid(id)?),
    })
}
