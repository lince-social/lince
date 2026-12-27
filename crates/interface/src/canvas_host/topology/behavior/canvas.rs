use super::{Host,Request,copies,now,typed};
use crate::canvas_host::topology::{self,Op};
use crate::canvas_host::{Scene,View,kanban::arrange,setting};
use crate::geist::canvas::{Board,Edit,Topology};
use lince_scene::{Content,Pid};
use serde_json::{Value,json};

fn read(scene:&Scene,view:&View,ws:Pid,version:u64,offset:usize)->Result<Value,String> {
    const PAGE:usize=64;
    let data=topology::model(scene,view,ws,version)?;
    let max=[data.objects.len(),data.rooms.len(),data.terrain.len(),data.walls.len(),data.lights.len()]
        .into_iter().max().unwrap_or_default();
    if offset>max {return Err("Read Topology again from the first page".into());}
    let next=offset.saturating_add(PAGE);
    let objects=data.objects.iter().skip(offset).take(PAGE).map(|(id,_)|{
        let p=&scene.placements[id];
        json!({"uid":id.ulid(),"position":p.pos.to_units(),"room":p.room.map(|r|r.room.ulid()),
            "mesh":data.model_shown.get(id).map(|(_,scale,rgb)|json!({"scale_permille":scale,"rgb":rgb})),
            "density":data.effective_density.get(id).map(|d|d.kg_m3),
            "draft":data.derived.get(id).map(|d|&d.generation)})
    }).collect::<Vec<_>>();
    let rooms=data.rooms.iter().skip(offset).take(PAGE).map(|r|r.pid.ulid()).collect::<Vec<_>>();
    let walls=data.walls.iter().skip(offset).take(PAGE).map(|(id,w)|json!({
        "uid":id.ulid(),"width":w.width,"height":w.height,"left":w.target.left,
        "right":w.target.right,"lintel":w.target.lintel,
    })).collect::<Vec<_>>();
    let terrain=data.terrain.iter().skip(offset).take(PAGE).map(|(id,_)|id.ulid()).collect::<Vec<_>>();
    let lights=data.lights.iter().skip(offset).take(PAGE).map(|(id,_)|id.ulid()).collect::<Vec<_>>();
    Ok(json!({"workspace":ws.ulid(),"version":version.to_string(),"next_offset":(next<max).then_some(next),
        "view":{"working_plane":data.view.working_plane,"selection_depth":data.view.selection_depth},
        "objects":objects,"rooms":rooms,"lights":lights,"terrain":terrain,"walls":walls,
        "counts":{"objects":data.objects.len(),"rooms":data.rooms.len(),"terrain":data.terrain.len(),
            "lights":data.lights.len(),"walls":data.walls.len()}}))
}

pub(super) fn perform(host:&mut Host,req:&Request,edit:&Edit,view:&View,
    scene:&Scene,version:u64,ws:Pid)->Result<Value,String>{
    let pid=req.pid;
    if setting(scene,ws,crate::practice::KEY).is_some() || crate::trash::trashed_at(scene,ws).is_some() {
        return Err("Choose a local workspace".into());
    }
    let Content::Native{kind}=&scene.placements[&pid].content else {
        return Err("Open a Kanban or Topology editor".into());
    };
    let mut inventory=None;
    let mut copies_request=None;
    let mut undo=None;
    let (mut ops,refresh)=match edit {
        Edit::Board(action) if kind.as_ref()=="kanban"=>{
            let op=match action {
                Board::Arrange=>arrange::Op::Arrange,
                Board::Source{organ}=>{
                    if organ.as_deref().is_some_and(|s|!nucleus::valid_uid(s,"r")) {
                        return Err("Choose a stable Organ Record UID".into());
                    }
                    arrange::Op::Source(organ.clone())
                }
            };
            arrange::plan(scene,pid,&op)?
        }
        Edit::Topology(action) if kind.as_ref()==topology::ENTRY.kind=>{
            let op=typed::topology(scene,ws,action.clone())?;
            topology::check_material_selection(&op,pid,&view.selected)?;
            let ops=match op {
                Op::Read=>{
                    let Topology::Read{offset}=action else { return Err("Expected a scene read".into()) };
                    return read(scene,view,ws,version,offset.unwrap_or_default());
                }
                Op::Undo(redo)=>{undo=Some(redo);Vec::new()}
                Op::CollectVariants=>{
                    inventory=Some(copies::inventory(&host.assets)?);
                    Vec::new()
                }
                Op::MeshCopies{targets,permille,rgb}=>{
                    let checked=copies::checked_targets(scene,ws,&targets,permille,rgb)?;
                    copies_request=Some((checked,permille,rgb));
                    Vec::new()
                }
                op=>topology::edit(scene,ws,op)?,
            };
            (ops,Vec::new())
        }
        _=>return Err("The saved editor does not own this operation".into()),
    };
    let selected=view.selected.iter().map(|p|p.ulid()).collect::<Vec<_>>();
    let files=inventory.as_ref().map(|files|files.iter().map(|(id,(file,hash))|{
        (id.as_ref(),file,hash.to_hex().to_string())
    }).collect::<Vec<_>>());
    let guard=nucleus::json::sha256_hex(&(pid.ulid(),req.item,ws.ulid(),version,
        &req.fingerprint,selected,&files)).map_err(|e|e.to_string())?;
    let Some(commit)=&req.commit else {
        return Ok(json!({"review":true,"guard":guard,"workspace":ws.ulid(),
            "version":version.to_string(),"operations":ops.len(),"redo":undo,
            "packages":files.as_ref().map(Vec::len),
            "models":copies_request.as_ref().map(|(models,_,_)|models.len())}));
    };
    let expires=commit.expires_at_ms;
    let live=|| !req.reply.is_closed() && now()<expires;
    if commit.guard!=guard || !live() {
        return Err("The reviewed canvas changed or the decision expired".into());
    }
    if let Some((models,scale,rgb))=copies_request {
        ops=copies::edit_targets(models,scale,rgb,&host.assets)?;
    }
    let mut operations=ops.len();
    let mut conflicts=0;
    let changed=ops.iter().filter_map(topology::written).map(Pid::ulid)
        .collect::<std::collections::BTreeSet<_>>().into_iter().take(64).collect::<Vec<_>>();
    if !live() {return Err("Canvas request expired".into());}
    let flushed=if let Some(redo)=undo {
        let reply=host.adder.undo_at(redo,version,ws,expires).ok_or("Canvas closed")?;
        (operations,conflicts)=host.await_reply(reply)?.ok_or("No current reviewed undo")?;
        host.writer.flush_blocking(std::time::Duration::from_secs(2)).is_ok()
    } else if let Some(files)=inventory {
        copies::retire(&host.assets,&mut host.writer,files,live)?;
        true
    } else if ops.is_empty() {
        true
    } else {
        let owner = match edit {
            Edit::Board(_) => nucleus::canvas::Editor::Kanban,
            Edit::Topology(_) => nucleus::canvas::Editor::Topology,
        };
        host.commit_editor((owner, ws),version,ops,refresh,scene,Box::new(move ||now()<expires))?
    };
    let accepted=if operations==0{version}else{host.read()?.1};
    let subject=if undo.is_some(){crate::geist::canvas::HISTORY.to_owned()}else{pid.ulid()};
    Ok(json!({"ticket":commit.ticket,"owner":"desktop","outcome":{
        "applied":true,"operations":operations,"flushed":flushed,"conflicts":conflicts,"changed":changed,
        "subject":subject,"workspace":ws.ulid(),"version":accepted.to_string()
    }}))
}
