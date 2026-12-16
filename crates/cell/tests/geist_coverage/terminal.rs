//! A real terminal on the service stream. Only a private child starts a
//! shell, with a fresh home, no inherited credentials and fixed input.
use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::time::Duration;

pub(crate) const CHILD: &str = "--private-pty-service";

pub(crate) async fn exercise(out: &mut Receipts) {
    let home = tempfile::tempdir().unwrap();
    let mut process = tokio::process::Command::new(std::env::current_exe().unwrap());
    process.arg(CHILD).kill_on_drop(true).env_clear()
        .env("HOME", home.path()).env("XDG_CONFIG_HOME", home.path().join("config"))
        .env("XDG_DATA_HOME", home.path().join("data")).env("XDG_STATE_HOME", home.path().join("state"))
        .env("XDG_CACHE_HOME", home.path().join("cache")).env("XDG_RUNTIME_DIR", home.path())
        // Include the system stty on NixOS without inheriting user tools.
        .env("SHELL", "/bin/sh").env("PATH", "/run/current-system/sw/bin:/usr/bin:/bin")
        .env("LANG", "C").current_dir(home.path());
    if let Some(path) = std::env::var_os("LD_LIBRARY_PATH") {
        process.env("LD_LIBRARY_PATH", path);
    }
    let child = process.output().await.unwrap();
    assert!(child.status.success(), "private terminal fixture: {}\n{}", child.status,
        String::from_utf8_lossy(&child.stderr));
    let replies: Receipts = serde_json::from_slice(&child.stdout).unwrap();
    for member in ["services/terminal_open", "services/terminal_input",
        "services/terminal_resize", "services/terminal_close",
        "replies/terminal_opened", "replies/terminal_data", "replies/terminal_exit",
        "services.command/run","services.command/resize","services.command/input",
        "services.command/read","services.command/stop","services.command/history"] {
        assert!(replies.contains_key(member), "{member}");
    }
    // The main service fixture owns the command envelope and history
    // operation, including the direct/event response equivalence check.
    out.extend(replies.into_iter().filter(|(key,_)|
        !matches!(key.as_str(),"services/command"|"services.command/history")));
}

async fn command(owner:&dyn Owner, out:&mut Receipts, payload:Value) -> Value {
    let args=json!({"id":nucleus::new_uid("r"),"request":payload});
    request(owner,out,"journal","command",args).await["result"].clone()
}

// Command journals end a page at the first output chunk. The PTY can echo
// input and split program output across distinct chunks.
async fn read_page(owner:&dyn Owner, out:&mut Receipts, request:&mut Value) -> Value {
    let page=command(owner,out,request.clone()).await;
    let offset=request["offset"].as_u64().unwrap();
    let next=page["next_offset"].as_u64().unwrap();
    if page["events"].as_array().unwrap().is_empty() {
        assert_eq!(next,offset);
        if page["complete"]!=true {
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
    } else {
        assert!(next>offset);
    }
    request["offset"]=json!(next);
    page
}

// Unlike a saved Karma command definition, a terminal run belongs to a
// Command Record. Exercise each operation on that same isolated journal.
async fn journal(engine:&Engine,owner:&dyn Owner,out:&mut Receipts) {
    let script=r#"IFS= read -r value
printf 'journal-%s\n' "$value"
IFS= read -r rest"#;
    let uid=engine.act(Action::CreateRecord{slug:None,kind:nucleus::RecordKind::Command,
        head:"Private journal".into(),body:script.into(),quantity:0.},None)
        .await.unwrap().created.unwrap();
    let started=command(owner,out,json!({"operation":"run","command":uid,"script":script,
        "cwd":std::env::current_dir().unwrap()})).await;
    let run=started["run"]["id"].as_str().unwrap();
    assert_eq!(started["run"]["command"],uid);
    command(owner,out,json!({"operation":"resize","command":uid,"run":run,
        "cols":113,"rows":43})).await;
    command(owner,out,json!({"operation":"input","command":uid,"run":run,
        "data_base64":STANDARD.encode(b"verified\r")})).await;
    let mut read=json!({"operation":"read","command":uid,"run":run,"offset":0});
    tokio::time::timeout(Duration::from_secs(10),async {
        let mut bytes=Vec::new();
        let mut resized=false;
        loop {
            let first=read["offset"]==0;
            let page=read_page(owner,out,&mut read).await;
            assert_eq!(page["complete"],false,"Command ended before cancellation");
            let events=page["events"].as_array().unwrap();
            if first {
                assert_eq!(events[0]["event"],"started");
                assert_eq!(events[0]["run"]["id"],run);
            }
            resized|=events.iter().any(|e|e["event"]=="resize" && e["cols"]==113 && e["rows"]==43);
            for row in events.iter().filter(|e|e["event"]=="output") {
                bytes.extend(STANDARD.decode(row["data_base64"].as_str().unwrap()).unwrap());
            }
            if resized && String::from_utf8_lossy(&bytes).contains("journal-verified") { break; }
        }
    }).await.expect("Command journal did not record the script's output");
    let stop=json!({"operation":"stop","command":uid,"run":run});
    command(owner,out,stop.clone()).await;
    tokio::time::timeout(Duration::from_secs(10),async {
        let mut last=Value::Null;
        loop {
            let page=read_page(owner,out,&mut read).await;
            if let Some(event)=page["events"].as_array().unwrap().last() {
                last=event.clone();
            }
            if page["complete"]==true {
                assert_eq!(last["event"],"finished");
                assert_eq!(last["error"],"Stopped by user");
                break;
            }
        }
    }).await.expect("Command cancellation did not close its journal");
    let history=command(owner,out,json!({"operation":"history","command":uid})).await;
    assert_eq!(history["runs"][0]["id"],run);
    assert!(history["runs"][0]["finished_ms"].is_number());
    let closed=call("journal","command",json!({"id":"retired","request":stop}));
    let guard=owner.handle(None,Intent::Check(closed.clone())).await.unwrap();
    assert!(owner.handle(None,apply(&closed,guard["guard"].clone())).await.is_err());
    owner.handle(None,Intent::Release(binding("journal"))).await.unwrap();
}

async fn send(owner: &dyn Owner, out: &mut Receipts, member: &str, args: Value) {
    let remote = call("shell", member, args.clone());
    assert!(owner.handle(Some("guest"), Intent::Check(remote)).await.is_err());
    let result = request(owner, out, "shell", member, args).await;
    assert_eq!(result, json!({"accepted":true}));
}

pub(crate) async fn child() {
    let home = std::env::current_dir().unwrap();
    assert_eq!(home, PathBuf::from(std::env::var_os("HOME").unwrap()));
    std::fs::create_dir(home.join("private")).unwrap();
    let cell = Box::pin(cell::Cell::open_command(cell::CellOptions {
        data_dir: Some(home.join("private")), ..Default::default()
    })).await.unwrap();
    let service = cell.engine().behaviors.owner("services").unwrap();
    let owner = service.as_ref();
    let mut out = Receipts::new();
    send(owner, &mut out, "terminal_open", json!({"id":"demo","cols":80,"rows":24})).await;
    let opened = documents::event(owner, &mut out, "shell", "terminal_opened", Some("demo")).await;
    assert_eq!(opened["shell"], "/bin/sh");
    assert_eq!(opened["cwd"], json!(home));
    send(owner, &mut out, "terminal_resize", json!({"id":"demo","cols":111,"rows":37})).await;
    let data = STANDARD.encode(b"printf 'verified-%s\\n' terminal; stty size\r");
    send(owner, &mut out, "terminal_input", json!({"id":"demo","data_base64":data})).await;
    let query = call("shell", "events", json!({"after":0}));
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let page = owner.handle(None, Intent::Read(query.clone())).await.unwrap();
            assert_eq!(page["gap"], false);
            let mut bytes = Vec::new();
            for row in page["rows"].as_array().unwrap() {
                let event = &row["event"];
                if event["type"] == "terminal_data" && event["id"] == "demo" {
                    bytes.extend(STANDARD.decode(event["data_base64"].as_str().unwrap()).unwrap());
                }
            }
            let text = String::from_utf8_lossy(&bytes);
            if text.contains("verified-terminal") && text.contains("37 111") { break; }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }).await.expect("resized terminal did not execute its input");
    documents::event(owner, &mut out, "shell", "terminal_data", Some("demo")).await;
    send(owner, &mut out, "terminal_close", json!({"id":"demo"})).await;
    documents::event(owner, &mut out, "shell", "terminal_exit", Some("demo")).await;
    let closed = call("shell", "terminal_resize", json!({"id":"demo","cols":80,"rows":24}));
    let guard = owner.handle(None, Intent::Check(closed.clone())).await.unwrap();
    assert!(owner.handle(None, apply(&closed, guard["guard"].clone())).await.is_err());
    owner.handle(None, Intent::Release(binding("shell"))).await.unwrap();
    assert_eq!(owner.handle(None, Intent::Read(query)).await.unwrap()["rows"], json!([]));
    Box::pin(journal(cell.engine(),owner,&mut out)).await;
    drop(service);
    cell.shutdown().await;
    println!("{}", serde_json::to_string(&out).unwrap());
}
