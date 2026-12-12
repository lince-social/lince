//! Local operator's native scene and site journal. Branches and candidates
//! use the same canonical identities as the Cell. The model is a full
//! editable Scene document, so nested placements and exact shape histories
//! survive reopening. A Workspace import is a fork of its saved scene.
mod native;
use engine::{Engine,geist::{Owner,Intent,Lease}};
use lince_content::jobs::Poster;
use lince_journal::{codec,model::ModelStore};
use lince_laboratory::geist::{
    Digest,adoption::{Branch,Product},
    control::store::Snapshot,
    site::project::{self,Candidate,NativeReview,Operation,Reply,Request,Selection,Verified},
};
use lince_scene::{Pid,doc::Document};
use lince_worker::{Cancel,Launcher};
use nucleus::geist::Call;
use serde::{Deserialize,Serialize};
use serde_json::{Value,json};
use std::{
    fs::{self,File},io::{Read,Write},path::{Path,PathBuf},sync::Arc,time::Duration,
};

fn error(e:impl std::fmt::Display)->String{e.to_string()}
fn digest(t:&impl Serialize)->Result<Digest,String>{nucleus::json::sha256(t).map_err(error)}
fn name(t:&impl Serialize)->Result<String,String>{nucleus::json::sha256_hex(t).map_err(error)}
fn now()->i64{nucleus::execution::now().timestamp_millis()}

const MEMBERS:&[&str]=&["project","scene","capture","channels","preview","keep","undo"];
const LIMIT:u64=64<<20;

pub(crate) fn attach(engine:&Engine,data:&Path,poster:Poster)->Result<Lease,String>{
    let root=utils::config::lince_data_dir().unwrap_or_else(||data.to_owned())
        .join("geist").join("v1").join(name(&Option::<String>::None)?);
    engine.behaviors.attach("design".into(),Arc::new(Design{
        root,db:engine.store.clone(),poster,capacity:Arc::new(tokio::sync::Semaphore::new(4)),
    }))
}

struct Design{
    root:PathBuf,
    db:store::Store,
    poster:Poster,
    capacity:Arc<tokio::sync::Semaphore>,
}

struct Stop(Arc<Cancel>);
impl Drop for Stop{fn drop(&mut self){self.0.cancel();}}

#[async_trait::async_trait]
impl Owner for Design{
    async fn handle(&self,actor:Option<&str>,intent:Intent)->Result<Value,String>{
        if actor.is_some(){return Err("Design belongs to the local operator".into());}
        match intent {
            Intent::Describe(ref member)=>return describe(member.as_deref()),
            Intent::Release(_)=>return Ok(json!({"holds":0})),
            _=>{}
        }
        let permit=self.capacity.clone().try_acquire_owned().map_err(|_|"Native scene owner busy")?;
        let cell=store::cells::local(&self.db.pool).await.map_err(error)?.ok_or("Local Cell unavailable")?;
        let root=self.root.clone();
        let poster=self.poster.clone();
        let cancel=Arc::new(Cancel::new().map_err(error)?);
        let _cancel=Stop(cancel.clone());
        tokio::task::spawn_blocking(move||{
            let _permit=permit;
            if let Intent::Discover(args)=&intent{
                return discover(&root,args);
            }
            let (call,decision)=match intent{
                Intent::Read(call)=>(call,Decision::Read),
                Intent::Check(call)=>(call,Decision::Check),
                Intent::Apply{call,guard,ticket,expires_at_ms,..}=>(call,Decision::Apply{guard,ticket,expires_at_ms}),
                _=>return Err("Unavailable design intent".into()),
            };
            call.validate()?;
            if call.owner!="design" || call.version!=1 || !call.part.is_empty()
                || call.subject.trim().is_empty() || call.subject.len()>512 || !MEMBERS.contains(&call.member.as_str()){
                return Err("Use a version 1 design member with a site branch as subject".into());
            }
            if matches!(decision,Decision::Read)==matches!(call.member.as_str(),"keep"|"undo"){
                return Err("Use a reviewed action for design changes".into());
            }
            let actor=digest(&(&cell.uid,Option::<String>::None,&call.subject))?;
            let key=name(&call.subject)?;
            let args=if call.args.is_null(){json!({})}else{call.args.clone()};
            let args:Arguments=serde_json::from_value(args).map_err(error)?;
            let operation=Work{dir:root.join("designs").join(&key),site:root.join("sites").join(&key),
                root,actor,poster,cancel,call,decision,args};
            operation.perform()
        }).await.map_err(error)?
    }
}

fn describe(member:Option<&str>)->Result<Value,String>{
    if member.is_some_and(|m|!MEMBERS.contains(&m)){return Err("Unknown design member".into());}
    Ok(json!({
        "owner":"design","version":1,"members":MEMBERS,
        "subject":"Name of the local Laboratory site branch",
        "reads":{
            "project":{"offset":0,"limit":64},
            "scene":{"offset":0,"limit":64},
            "capture":{"workspace":true,"bounds":[[-10,-10,-10],[10,10,10]],"proxy_m":[1.0,1.0,1.0]},
            "channels":{"fields":[{"name":"east","quantity":{"Centre":{"part":1,"axis":0}},"write":[-10,10]}]},
            "preview":{"candidate":"Full candidate ID from the site preview"}
        },
        "actions":{"keep":{"candidate":"The same site candidate ID"},"undo":{"head":"Current design head"}},
        "input":"Preview and keep accept a candidate, an inline input, or operations over the current project. With no payload they promote the current site. Use workspace on first adoption to fork the open saved scene. Use bounds and proxy_m to project existing occurrences.",
        "example":Request::example(),
        "operations":project::operations(),
        "templates":lince_laboratory::geist::scenarios::portable::drawings()?,
        "review":true,
    }))
}

fn private(path:&Path)->Result<(),String>{
    let mut builder=fs::DirBuilder::new();
    #[cfg(unix)]{
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.recursive(true).create(path).map_err(error)
}

fn record(dir:&Path,subject:&str)->Result<(),String>{
    let path=dir.join("name.json");
    if path.is_file(){
        if load::<String>(&path)?!=subject{return Err("Design name conflict".into());}
        return Ok(());
    }
    let mut file=tempfile::NamedTempFile::new_in(dir).map_err(error)?;
    file.write_all(&serde_json::to_vec(subject).map_err(error)?).map_err(error)?;
    file.as_file().sync_all().map_err(error)?;
    file.persist(&path).map_err(error)?;
    File::open(dir).and_then(|f|f.sync_all()).map_err(error)
}

fn discover(root:&Path,args:&Value)->Result<Value,String>{
    if args.get("subject").is_some(){return describe(None);}
    let dir=root.join("designs");
    let mut names=Vec::new();
    let offset=args["offset"].as_u64().unwrap_or(0) as usize;
    let limit=args["limit"].as_u64().unwrap_or(64).clamp(1,256) as usize;
    if dir.is_dir(){
        for entry in fs::read_dir(&dir).map_err(error)? {
            let entry=entry.map_err(error)?;
            if !entry.file_type().map_err(error)?.is_dir(){continue;}
            let path=entry.path().join("name.json");
            if !path.is_file(){continue;}
            let key=load::<String>(&path)?;
            if name(&key)?==entry.file_name().to_string_lossy(){
                names.push(key);
            }
            if names.len()>8192{return Err("Design catalog exceeds the local index limit".into());}
        }
    }
    names.sort();
    let end=offset.saturating_add(limit).min(names.len());
    let designs=&names[offset.min(end)..end];
    Ok(json!({"owner":"design","members":MEMBERS,"branches":designs,"next":(end<names.len()).then_some(end)}))
}

fn load<T:serde::de::DeserializeOwned>(path:&Path)->Result<T,String>{
    let meta=fs::symlink_metadata(path).map_err(|_|"Missing local artifact")?;
    if !meta.is_file() || meta.len()>LIMIT{return Err("Invalid local artifact".into());}
    let f=File::open(path).map_err(|_|"Cannot open local artifact")?;
    serde_json::from_reader(std::io::BufReader::new(f.take(LIMIT+1))).map_err(error)
}

enum Decision{
    Read,Check,Apply{guard:Value,ticket:String,expires_at_ms:i64}
}

#[derive(Default,Deserialize)]
#[serde(default,deny_unknown_fields)]
struct Arguments {
    candidate:Option<String>,
    input:Option<Box<Request>>,
    operations:Option<Vec<Operation>>,
    head:Option<Digest>,
    fields:Vec<project::Field>,
    workspace:bool,
    bounds:Option<[[f64;3];2]>,
    proxy_m:Option<[f64;3]>,
    offset:usize,
    limit:Option<usize>,
    revision:Option<Digest>,
    part:Option<u64>,
    receipt:Option<u64>,
}

struct Work {
    root:PathBuf,dir:PathBuf,site:PathBuf,actor:Digest,
    poster:Poster,cancel:Arc<Cancel>,call:Call,decision:Decision,args:Arguments,
}

