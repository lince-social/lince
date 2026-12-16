//! A private, lease-bound Simulation worker. Only reviewed operations start a
//! Cell. Discovery and review work before the first Cell or UI component exists.
use super::{digest, error, name, now};
use ::simulation::{proposal, worker::{self, Request, Response}};
use engine::geist::Intent;
use nucleus::geist::{Call, Revision};
use serde_json::{Value, json};
use std::{collections::BTreeMap, time::Duration};
use tokio::sync::Mutex;

mod peer;
use peer::Peer;
#[cfg(test)]
mod tests;

const READS: &[&str] = &[
    "simulation/status",
    "simulation/quantity",
    "simulation/proposal",
];
const ACTIONS: &[&str] = &[
    "simulation/action",
    "simulation/pair",
    "simulation/sync",
    "simulation/stop",
    "simulation/edit/text",
    "simulation/edit/property",
    "simulation/edit/work",
];

const MAX_SESSIONS: usize = 8;
const MAX_BYTES: usize = 256 << 10;
const MAX_SESSION_BYTES: usize = 8 << 20;
const MAX_STEPS: u64 = 512;
const MAX_RECEIPTS: usize = 4096;

pub(super) fn known(member:&str) -> bool {
    READS.contains(&member) || ACTIONS.contains(&member)
}

pub(super) fn handles(intent:&Intent) -> bool {
    match intent {
        Intent::Read(c) | Intent::Check(c) | Intent::Apply{call:c,..} => known(&c.member),
        Intent::Discover(args) => args["kind"]=="simulation",
        _ => false,
    }
}

pub(super) fn describe() -> Value {
    json!({
        "reads":READS, "actions":ACTIONS,
        "signatures":signatures(),
        "owner":"design", "version":1, "subject":"Private simulation name",
        "lifetime":"First reviewed action opens an in-memory Cell. Stop or release its binding to erase the session.",
        "grant":{"reads":"local record:read","actions":"local record:update","review":true},
        "limits":{"sessions":MAX_SESSIONS,"steps":MAX_STEPS,"request_bytes":MAX_BYTES,"input_bytes":MAX_SESSION_BYTES},
        "arguments":{
            "simulation/action":{"action":{"action":"create-record","kind":"plain","head":"Study","body":"","quantity":1.0}},
            "simulation/pair":{"code":"companion"},
            "simulation/sync":{}, "simulation/stop":{}, "simulation/status":{},
            "simulation/quantity":{"record":"Record UID returned by the private worker"},
            "simulation/proposal":{"record":"Record UID returned by the private worker"},
            "simulation/edit/text":{"record":"Record UID","head":"Review","body":"Revised notes"},
            "simulation/edit/property":{"record":"Record UID","mutation":{"kind":"quantity","value":"3.25"}},
            "simulation/edit/work":{"record":"Record UID","value":{"estimate_min":30}}
        },
        "action":"Use an Engine action supported by Simulation. Shell commands use simulated effects.",
        "pair":"Only the session's own loopback companion is available. External codes are refused.",
        "proposal":"Supply record and the fields of an Edit. Its kind is fixed by the member.",
        "edit_schema":schemars::schema_for!(proposal::Edit),
    })
}

// Destructure the actual worker and the two private session inputs. The
// caller selects a record alongside an Edit, never inside its mutation.
fn signatures() -> Value {
    use engine::{actions::Action,record_change::Mutation};
    use proposal::Edit;
    let requests=lince_laboratory::geist_owner_arguments!(Request {
        "action" => Action { action:Action },
        "pair" => Pair { code:String },
        "quantity" => Quantity { record:String },
    });
    let mut edits=lince_laboratory::geist_owner_arguments!(Edit {
        "property" => Property { mutation:Mutation },
        "text" => Text { head:Option<String>, body:Option<String> },
        "work" => Work { value:Value },
    });
    let session=lince_laboratory::geist_owner_arguments!(tuple Input {
        "edit" => Edit(record:String,edit:proposal::Edit),
        "proposal" => Proposal(record:String),
    } in json!({}));
    for fields in edits.as_object_mut().unwrap().values_mut() {
        fields["record"]=session["edit"]["0"].clone();
    }
    json!({
        "simulation":requests, "simulation-edits":edits,
        "simulation-reads":{"simulation/proposal":{"record":session["proposal"]["0"]}},
    })
}

struct Session {
    binding:Revision,
    id:String,
    peer:Peer,
    companion:Option<Peer>,
    last:Option<proposal::Proposal>,
    steps:u64,
    bytes:usize,
}

struct Receipt {
    binding:Revision,
    request:String,
    expires:i64,
    result:Result<Value, String>,
}

struct State {
    incarnation:String,
    sessions:BTreeMap<String, Session>,
    receipts:BTreeMap<String, Receipt>,
}

pub(super) struct Registry(Mutex<State>);

impl Default for Registry {
    fn default() -> Self {
        Self(Mutex::new(State {
            incarnation:nucleus::new_uid("simulation"),
            sessions:BTreeMap::new(), receipts:BTreeMap::new(),
        }))
    }
}

impl Registry {
    pub(super) async fn release(&self, binding:&Revision) -> Result<Value, String> {
        let mut state = self.0.lock().await;
        let before = state.sessions.len();
        state.sessions.retain(|_,s|s.binding!=*binding);
        state.receipts.retain(|_,r|r.binding!=*binding);
        if state.sessions.len()!=before {
            state.incarnation=nucleus::new_uid("simulation");
        }
        Ok(json!({"holds":0,"disposed":before-state.sessions.len()}))
    }
}

enum Input {
    Request(Box<Request>),
    Proposal(String),
    Edit(String, proposal::Edit),
}

fn parse(call:&Call, read:bool) -> Result<(Input,usize),String> {
    call.validate()?;
    if call.owner!="design" || call.version!=1 || !call.part.is_empty()
        || call.subject.trim().is_empty() || call.subject.len()>128
        || call.subject.contains(char::is_control) || !known(&call.member)
        || read!=READS.contains(&call.member.as_str())
    {
        return Err("Choose a named private simulation and the matching read or reviewed action".into());
    }
    let bytes=serde_json::to_vec(&call.args).map_err(error)?.len();
    if bytes>MAX_BYTES {return Err("Simulation arguments exceed 256 KiB".into());}
    let mut args = if call.args.is_null() {json!({})} else {call.args.clone()};
    let fields=args.as_object_mut().ok_or("Use named simulation arguments")?;
    if fields.contains_key("kind") {return Err("The simulation member selects the request kind".into());}
    let member=call.member.trim_start_matches("simulation/");
    let input=if member=="proposal" || member.starts_with("edit/") {
        let record=fields.remove("record").and_then(|v|v.as_str().map(str::to_string))
            .filter(|id|nucleus::valid_uid(id,"r")).ok_or("Choose a private Record UID")?;
        if member=="proposal" {
            if !fields.is_empty() {return Err("Choose a single private Record".into());}
            Input::Proposal(record)
        } else {
            fields.insert("kind".into(),json!(member.trim_start_matches("edit/")));
            let edit:proposal::Edit=serde_json::from_value(args).map_err(error)?;
            edit.validate().map_err(error)?;
            Input::Edit(record,edit)
        }
    } else {
        fields.insert("kind".into(),json!(member));
        let request:Request=serde_json::from_value(args).map_err(error)?;
        match &request {
            Request::Action{action} => ::simulation::scenario::validate_action(action).map_err(error)?,
            Request::Pair{code} if code!="companion" =>
                return Err("Pair only with the private companion".into()),
            Request::Quantity{record} if !nucleus::valid_uid(record,"r") =>
                return Err("Choose a private Record UID".into()),
            _=>{}
        }
        Input::Request(Box::new(request))
    };
    Ok((input,bytes))
}

async fn record_at(session:&Session, record:&str) -> Result<proposal::Record,String> {
    proposal::Record::read_bounded(
        &session.peer.cell().engine().store, record, MAX_BYTES as u64,
    ).await.map_err(error)
}

async fn request(peer:&Peer, request:Request) -> Result<Response,String> {
    let action=matches!(request,Request::Action{..});
    let work=Box::pin(worker::handle(peer.cell(),request));
    let reply=if action {
        peer.execution.set_time(now())?;
        peer.execution.scope(work).await
    } else {
        work.await
    };
    match reply.map_err(error)? {
        Response::Refused{code,message} => Err(format!("{} • {message}",code.as_deref().unwrap_or("Simulation refused"))),
        response => Ok(response),
    }
}

async fn read(session:Option<&Session>, input:Input) -> Result<Value,String> {
    let Some(session)=session else {
        if matches!(&input,Input::Request(r) if matches!(r.as_ref(),Request::Status)) {
            return Ok(json!({"kind":"closed","available":true}));
        }
        return Err("Create a private Record to start the simulation".into());
    };
    match input {
        Input::Proposal(record) => {
            let current=record_at(session,&record).await?;
            let proposal=session.last.as_ref().filter(|p|p.records.iter().any(|r|r.uid==record));
            Ok(json!({"current":current,"proposal":proposal,"step":session.steps}))
        }
        Input::Request(r) => {
            let mut value=serde_json::to_value(request(&session.peer,*r).await?).map_err(error)?;
            if value["kind"]=="ready" {
                // Never expose a real invitation outside the sandbox.
                value["pairing"]=json!("companion");
                value["paired"]=json!(session.companion.is_some());
            }
            value["step"]=json!(session.steps);
            Ok(value)
        }
        _=>Err("Use a reviewed operation for edits".into()),
    }
}

fn unexpired(deadline:i64) -> Result<(),String> {
    if now()>=deadline {Err("Private simulation review expired".into())} else {Ok(())}
}

async fn apply(state:&mut State, call:&Call, input:Input, binding:Revision, bytes:usize,
               expires:i64, before:Option<proposal::Record>) -> Result<Value,String> {
    if !state.sessions.contains_key(&call.subject) {
        let peer=Box::pin(Peer::open()).await?;
        unexpired(expires)?;
        state.sessions.insert(call.subject.clone(),Session {
            binding, id:nucleus::new_uid("simulation"), peer, companion:None,
            last:None, steps:0, bytes:0,
        });
    }
    let session=state.sessions.get_mut(&call.subject).ok_or("The simulation closed")?;
    session.steps+=1;
    session.bytes+=bytes;
    let mut proposal=None;
    let mut peer=None;
    let command=match input {
        Input::Request(r)=>match *r {
            Request::Pair{..}=>{
                let second=Box::pin(Peer::open()).await?;
                let Response::Ready{pairing,..}=request(&second,Request::Status).await? else {
                    return Err("Private companion did not publish an invitation".into());
                };
                peer=Some(second);
                Request::Pair{code:pairing}
            }
            r=>r,
        },
        Input::Edit(record,edit)=>{
            let engine=session.peer.cell().engine();
            let mut staged=proposal::Proposal::capture(engine,&engine.store,None,"simulation",now(),
                std::slice::from_ref(&record)).await.map_err(error)?;
            if staged.records.first()!=before.as_ref() {
                return Err("The private Record changed after review".into());
            }
            let change=proposal::Change{id:"review".into(),record,after_ms:0,edit};
            let id=staged.input_id(&change);
            let action=proposal::Edit::action(&change.edit,&change.record,&id,staged.base_ms)
                .map_err(error)?;
            staged.changes.push(change);
            proposal=Some(staged);
            Request::Action{action}
        }
        Input::Proposal(_)=>return Err("Use a private proposal read".into()),
    };
    unexpired(expires)?;
    let response=request(&session.peer,command).await?;
    if let Some(companion)=peer {session.companion=Some(companion);}
    let edit=proposal.as_ref().map(name).transpose()?;
    if proposal.is_some() {session.last=proposal;}
    let stop=matches!(&response,Response::Stopped);
    let mut value=serde_json::to_value(response).map_err(error)?;
    value["step"]=json!(session.steps);
    value["edit"]=json!(edit);
    value["replayed"]=json!(false);
    if stop {
        state.sessions.remove(&call.subject);
        state.incarnation=nucleus::new_uid("simulation");
    }
    Ok(value)
}

pub(super) async fn dispatch(registry:&Registry, intent:Intent) -> Result<Value,String> {
    let mut state=registry.0.try_lock().map_err(|_|"Private simulation owner is busy")?;
    let (call,submitted)=match intent {
        Intent::Discover(_)=>return Ok(json!({"owner":"design","simulation":describe(),
            "subjects":state.sessions.keys().collect::<Vec<_>>()})),
        Intent::Read(call)=>{
            let (input,_)=parse(&call,true)?;
            return Box::pin(read(state.sessions.get(&call.subject),input)).await;
        }
        Intent::Check(call)=>(call,None),
        Intent::Apply{call,guard,ticket,binding,expires_at_ms}=>
            (call,Some((guard,ticket,binding,expires_at_ms))),
        _=>return Err("Choose a private simulation operation".into()),
    };
    let (input,bytes)=parse(&call,false)?;
    let fingerprint=name(&call)?;
    if let Some((guard,ticket,binding,expires))=&submitted {
        unexpired(*expires)?;
        if ticket.is_empty() || ticket.len()>256 || binding.uid.is_empty() || binding.revision==0 {
            return Err("A bound simulation ticket is required".into());
        }
        let key=name(&(binding,ticket))?;
        if let Some(entry)=state.receipts.get(&key) {
            if entry.request!=name(&(&fingerprint,guard))? {
                return Err("The simulation ticket names a different reviewed operation".into());
            }
            let mut replay=entry.result.clone()?;
            replay["replayed"]=json!(true);
            return Ok(replay);
        }
    }
    let session=state.sessions.get(&call.subject);
    if let Some(s)=session {
        if submitted.as_ref().is_some_and(|(_,_,binding,_)|*binding!=s.binding) {
            return Err("Use the binding that opened this private simulation".into());
        }
        if call.member!="simulation/stop" && (s.steps>=MAX_STEPS || s.bytes+bytes>MAX_SESSION_BYTES) {
            return Err("The private simulation reached its limit. Stop it and begin another.".into());
        }
        if call.member=="simulation/pair" && s.companion.is_some() {
            return Err("This simulation already has a private companion".into());
        }
    } else if call.member!="simulation/action" || state.sessions.len()>=MAX_SESSIONS {
        return Err("Start with a reviewed action in an available private session".into());
    }
    let before=if let Input::Edit(record,_)=&input {
        Some(record_at(session.ok_or("Missing simulation")?,record).await?)
    } else {None};
    let guard=json!({"request":fingerprint,"basis":name(&(
        &state.incarnation,session.map(|s|(&s.id,s.steps)),&before,
    ))?});
    let Some((review,ticket,binding,expires))=submitted else {
        return Ok(json!({"review":true,"guard":guard,"simulation":call.subject,
            "operation":call.member,"change":call.args,"before":before,"private":true}));
    };
    if review!=guard {return Err("The simulation changed. Review again.".into());}
    let at=now();
    state.receipts.retain(|_,r|r.expires>at);
    if state.receipts.len()>=MAX_RECEIPTS {
        return Err("Too many pending private simulation receipts".into());
    }
    let key=name(&(&binding,&ticket))?;
    // Reserve before crossing the worker boundary. Dropped callers cannot
    // silently run the action a second time after an ambiguous commit.
    state.receipts.insert(key.clone(),Receipt {
        binding:binding.clone(), request:name(&(&fingerprint,&guard))?, expires,
        result:Err("Simulation interrupted. Inspect its status and review afresh.".into()),
    });
    let result=tokio::time::timeout(Duration::from_secs(15),
        Box::pin(apply(&mut state,&call,input,binding,bytes,expires,before)),
    ).await.unwrap_or_else(|_|Err("Private simulation timed out. Inspect its status before retrying.".into()));
    if let Some(r)=state.receipts.get_mut(&key) {r.result=result.clone();}
    result
}
