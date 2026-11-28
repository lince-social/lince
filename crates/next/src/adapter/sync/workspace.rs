use super::*;
use cell::{ClientMessage,ServerMessage};
use engine::workspace_sync::{self as ws,Client};
use std::collections::HashMap;
use tokio::{sync::mpsc,time::timeout};
pub(super) type Connections=HashMap<String,Arc<Mutex<Connection>>>;
pub(super) struct Connection{send:mpsc::Sender<ClientMessage>,responses:mpsc::Receiver<ServerMessage>,task:tokio::task::JoinHandle<()>,ready:bool}
impl Drop for Connection{fn drop(&mut self){self.task.abort();}}
async fn connect(cell:&CellRuntime,organ:&str)->Result<Connection,String>{
    let wire=cell.wire.read().await.clone().ok_or("Peer network unavailable")?;
    let connection=timeout(Duration::from_secs(30),wire.open_live(organ)).await.map_err(|_|"Organ connection timed out")?.map_err(strerr)?;
    let (send,input)=mpsc::channel(16);let (output,responses)=mpsc::channel(32);
    let task=tokio::spawn(async move{let _=cell::live_client::drive(connection,input,output,||{}).await;});
    let mut c=Connection{send,responses,task,ready:false};
    loop{match c.next().await?{ServerMessage::LiveHello{login_required}=>{c.ready=!login_required;return Ok(c);},ServerMessage::Error{message,..}=>return Err(message),_=>{}}}
}
impl Connection{
    async fn next(&mut self)->Result<ServerMessage,String>{
        timeout(Duration::from_secs(30),self.responses.recv()).await.map_err(|_|"Organ did not answer in time")?.ok_or_else(||"Organ disconnected".into())
    }
    async fn action(&mut self,cmd:ws::Command)->Result<Value,String>{
        if !self.ready{return Ok(json!({"login_required":true}));}
        let id=nucleus::new_uid("workspace");self.send.send(ClientMessage::Act{id:id.clone(),action:action(cmd)}).await.map_err(strerr)?;
        loop{match self.next().await?{
            ServerMessage::ActionOk{id:i,data,created,warnings,..}if i==id=>return Ok(data.unwrap_or_else(||json!({"created":created,"warnings":warnings}))),
            ServerMessage::Error{id:i,message,..}if i==id||i=="connection"=>return Err(message),_=>{}
        }}
    }
}
fn action(command:ws::Command)->Action{Action::Workspace{request:ws::Request{client:Client::default(),command}}}
pub(super) async fn list(cell:&CellRuntime)->Result<Value,String>{act(cell,action(ws::Command::List)).await}
pub(super) async fn execute(cell:&CellRuntime,sessions:&Sessions,cmd:ui::workspace::Command)->Result<Value,String>{
    use ui::workspace::Command::*;
    let host=match &cmd{Connect{host}|Login{host,..}|Logout{host}|Operation{host,..}|Protein{host,..}=>host.clone()};
    if matches!(cmd,Logout{..}){sessions.0.lock().await.remove(&host);return Ok(Value::Null);}
    if host.is_empty(){
        return match cmd{Connect{..}=>list(cell).await,Operation{op,..}=>act(cell,action(parse(op)?)).await,Protein{query:q,..}=>Ok(json!(query(cell,q).await?)),_=>Err("Choose a remote Organ first".into())};
    }
    let mut guard=sessions.0.lock().await;
    if matches!(&cmd,Connect{..}){guard.remove(&host);if guard.len()>=8{return Err("Sign out of another Organ first".into());}let conn=connect(cell,&host).await?;guard.insert(host.clone(),Arc::new(Mutex::new(conn)));}
    let connection=guard.get(&host).cloned().ok_or("Connect to this Organ first")?;drop(guard);let mut c=connection.lock().await;
    match cmd{
        Connect{..}=>c.action(ws::Command::List).await,
        Login{username,password,..}=>{
            c.ready=false;c.send.send(ClientMessage::LiveLogin{username,password}).await.map_err(strerr)?;
            loop{match c.next().await?{ServerMessage::SessionAuthenticated{..}|ServerMessage::LiveLoginOk{..}=>{c.ready=true;break;},ServerMessage::LiveLoginError{message}|ServerMessage::Error{message,..}=>return Err(message),_=>{}}}
            c.action(ws::Command::List).await
        }
        Operation{op,..}=>c.action(parse(op)?).await,
        Protein{query,..}=>{if !c.ready{return Err("Sign in first".into());}let id=nucleus::new_uid("protein");let protein=serde_json::from_value(query).map_err(strerr)?;
            c.send.send(ClientMessage::Subscribe{id:id.clone(),protein}).await.map_err(strerr)?;
            let result=loop{match c.next().await{Ok(ServerMessage::Snapshot{id:i,rows})if i==id=>break Ok(json!(&*rows)),Ok(ServerMessage::Error{id:i,message,..})if i==id=>break Err(message),Err(e)=>break Err(e),_=>{}}};
            let _=c.send.send(ClientMessage::Unsubscribe{id}).await;result
        }
        Logout{..}=>Ok(Value::Null),
    }
}
fn parse(mut v:Value)->Result<ws::Command,String>{
    match v["operation"].as_str(){Some("propose"|"review")=>v["request_id"]=json!(nucleus::new_uid("request")),Some("save_draft")=>v["uid"]=json!(nucleus::new_uid("draft")),_=>{}}
    serde_json::from_value(v).map_err(strerr)
}
