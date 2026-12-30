use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::io::{BufRead, Write};
use std::time::Duration;

pub(crate) const CHILD:&str="--private-geist-agent";

pub(crate) fn child() {
    let mut input = std::io::stdin().lock().lines();
    if std::env::args().nth(2).as_deref() == Some("--private-terminal") {
        println!("Private login prompt");
        std::io::stdout().flush().unwrap();
        if matches!(input.next(), Some(Ok(line)) if line == "sample") {
            println!("Synthetic response accepted");
            std::io::stdout().flush().unwrap();
        }
        let _ = input.next();
        return;
    }
    while let Some(Ok(line)) = input.next() {
        let request: Value = serde_json::from_str(&line).unwrap();
        if request["id"].is_null() {
            continue;
        }
        assert_eq!(request["method"],"initialize");
        let result = json!({"protocolVersion":1,
            "agentInfo":{"name":"Private Geist peer","version":"1"},
            "agentCapabilities":{},
            "authMethods":[{"type":"terminal","id":"test","name":"Private terminal",
                "args":["--private-terminal"],"env":{}}]});
        println!("{}",json!({"jsonrpc":"2.0","id":request["id"],"result":result}));
        std::io::stdout().flush().unwrap();
    }
}

async fn exchange(owner: &dyn Owner, out: &mut Receipts, args: &mut Value, expected: &str) {
    tokio::time::timeout(Duration::from_secs(10), async {
        let mut output = Vec::new();
        loop {
            let frames = request(owner, out, "login", "fiote_terminal", args.clone()).await;
            let frame = &frames[0]["frame"];
            assert!(frame["error"].is_null());
            assert_eq!(frame["trimmed"],false);
            assert!(frame["exit"].is_null());
            args["request"]["offset"] = frame["next"].clone();
            args["request"]["input"] = json!("");
            output.extend(STANDARD.decode(frame["data_base64"].as_str().unwrap()).unwrap());
            if String::from_utf8_lossy(&output).contains(expected) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }).await.expect("The private login terminal must make progress");
}

pub(super) async fn exercise(runtime:&cell::CellRuntime, dir:&std::path::Path, out:&mut Receipts) {
    let mut local = runtime.clone();
    let agent = local.engine.act(Action::CreateAgent {
        head:"Private login fixture".into(), operated_by:None,
    },None).await.unwrap().created.unwrap();
    local.fiote = Some(Arc::new(cell::fiote::Host::open(local.engine.clone(), dir.join("fixture-login"))
        .await.unwrap()));
    let service = local.geist_service_owner();
    let owner = service.as_ref();
    let directory = dir.canonicalize().unwrap();
    let config = json!({"command":std::env::current_exe().unwrap(),"args":[CHILD],"directory":directory});
    let configure = json!({"id":"configure","request":{"AgentConfigure":{"record":agent,"config":config}}});
    let info = request(owner,out,"login","fiote",configure).await;
    assert_eq!(info[0]["status"]["working_directory"]["scope"],"folder");
    let grant = json!({"id":"approve","request":{"ProjectAccess":{
        "record":agent,"thread":null,"directory":directory,"scope":"unrestricted","confirmed":true
    }}});
    let info = request(owner,out,"login","fiote",grant).await;
    assert_eq!(info[0]["status"]["working_directory"]["scope"],"unrestricted");
    let discover = json!({"id":"discover","request":{"AgentDiscover":{"record":agent,"config":config}}});
    let info = request(owner,out,"login","fiote",discover).await;
    assert_eq!(info[0]["status"]["agent_info"]["agentInfo"]["name"],"Private Geist peer");
    let authenticate = json!({"id":"open","request":{"AgentAuthenticate":{"record":agent,"method":"test"}}});
    let info = request(owner,out,"login","fiote",authenticate).await;
    let login = info[0]["status"]["agent_info"]["terminalLogin"].as_str().unwrap();
    let mut args = json!({"id":"terminal","request":{
        "record":agent,"login":login,"offset":0,"input":"","cols":80,"rows":24,"close":false,
    }});
    let open = call("login","fiote_terminal",args.clone());
    assert!(owner.handle(Some("foreign-reader"), Intent::Check(open.clone())).await.is_err());
    let checked = owner.handle(None, Intent::Check(open.clone())).await.unwrap();
    assert_eq!(checked["review"],true);
    let mut stale = open.clone();
    stale.args["request"]["login"] = json!("retired");
    let denied = owner.handle(None,apply(&stale,checked["guard"].clone())).await.unwrap_err();
    assert!(denied.contains("earlier login"),"{denied}");
    exchange(owner,out,&mut args,"Private login prompt").await;
    args["request"]["input"] = json!(STANDARD.encode(b"sample\n"));
    args["request"]["cols"] = json!(91);
    exchange(owner,out,&mut args,"Synthetic response accepted").await;
    let cursor = args["request"]["offset"].as_u64().unwrap();
    assert!(cursor > 0);
    args["request"]["close"] = json!(true);
    let closed = request(owner,out,"login","fiote_terminal",args).await;
    assert_eq!(closed[0]["type"],"fiote_terminal");
    let ended = owner.handle(None,apply(&open,checked["guard"].clone())).await.unwrap_err();
    assert!(ended.contains("has ended"),"{ended}");
    let cancel = json!({"id":"cancel","request":{"AgentCancelLogin":{"record":agent}}});
    let info = request(owner,out,"login","fiote",cancel).await;
    assert_eq!(info[0]["status"]["agent_info"]["loginPending"],false);
    for key in ["services/fiote_terminal","replies/fiote_terminal"] {
        let proof=out.get_mut(key).unwrap();
        proof["refusal"]=json!("delegated caller, superseded login and closed terminal");
        proof["readback"]=json!({"bytes":cursor,"accepted":true,"closed":true});
    }
    owner.handle(None,Intent::Release(binding("login"))).await.unwrap();
}
