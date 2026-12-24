//! Real stdio bridge, isolated credentials. No raw protocol frames in diagnostics.
use super::*;
use serde_json::Value;
use std::{path::Path, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines},
    process::{Child, ChildStdout, Command},
    time::timeout,
};

struct Peer {
    child: Child,
    lines: Lines<BufReader<ChildStdout>>,
    id: u64,
}

impl Peer {
    async fn start(home: &Path, env: &Value) -> Self {
        let binary = std::env::var_os("LINCE_MCP_TEST_BIN").unwrap();
        assert!(Path::new(&binary).is_absolute());
        let mut process = Command::new(binary);
        process
            .arg("--mcp-stdio")
            .env_clear()
            .current_dir(home)
            .env("HOME", home)
            .env("XDG_CONFIG_HOME", home.join("config"))
            .env("XDG_DATA_HOME", home.join("data"))
            .env("XDG_STATE_HOME", home.join("state"))
            .env("XDG_CACHE_HOME", home.join("cache"));
        for key in ["LINCE_MCP_PAIRING", "LINCE_MCP_TOKEN", "XDG_RUNTIME_DIR"] {
            process.env(key, env[key].as_str().expect("Missing bridge environment"));
        }
        let mut child = process
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let mut peer = Self {
            child,
            lines,
            id: 0,
        };
        let init = peer
            .rpc(
                "initialize",
                json!({"protocolVersion":"2025-06-18",
            "capabilities":{}, "clientInfo":{"name":"Lince fixture","version":"1"}}),
            )
            .await;
        assert!(init.is_some_and(|value| value["capabilities"].is_object()));
        peer.write(json!({"jsonrpc":"2.0","method":"notifications/initialized"}))
            .await
            .unwrap();
        peer
    }

    async fn write(&mut self, value: Value) -> Option<()> {
        let input = self.child.stdin.as_mut()?;
        input
            .write_all(format!("{value}\n").as_bytes())
            .await
            .ok()?;
        input.flush().await.ok()
    }

    async fn rpc(&mut self, method: &str, params: Value) -> Option<Value> {
        self.id += 1;
        let id = self.id;
        timeout(Duration::from_secs(10), async {
            self.write(json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))
                .await?;
            loop {
                let line = self.lines.next_line().await.ok()??;
                let mut answer: Value = serde_json::from_str(&line).ok()?;
                if answer["id"] == id {
                    return answer.get_mut("result").map(Value::take);
                }
            }
        })
        .await
        .expect("Bridge did not answer or close")
    }

    async fn tool(&mut self, name: &str, args: Value) -> Option<Value> {
        let reply = self
            .rpc("tools/call", json!({"name":name,"arguments":args}))
            .await?;
        serde_json::from_str(reply["content"][0]["text"].as_str()?).ok()
    }
}

#[tokio::test]
#[ignore = "Requires the current Lince binary at LINCE_MCP_TEST_BIN and isolated HOME and XDG directories"]
async fn exported_pairings_reconnect_with_fresh_reads_and_revoke_live_clients() {
    let (host, _, root, private, _) = fixture(false).await;
    let target = host
        .engine
        .act(
            Action::CreateRecord {
                slug: None,
                kind: nucleus::RecordKind::Plain,
                head: "Round".into(),
                body: String::new(),
                quantity: 0.,
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    let mut clients = Vec::new();
    for (name, write) in [("Editor", true), ("Monitor", false)] {
        let (list, _) = host
            .external_agents(json!({"op":"add","name":name,"permissions":{
            "read":true,"write":write,"karma":false,"manage_commands":false,
            "execute_commands":false,"records":[target]}}))
            .await
            .unwrap();
        let id = list
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["name"] == name)
            .unwrap()["id"]
            .clone();
        let (_, private_config) = host
            .external_agents(json!({"op":"copy","id":id,"revision":1,"toml":write}))
            .await
            .unwrap();
        let config = private_config.unwrap();
        let env = if write {
            let (_, assignments) = config.0.split_once("[mcp_servers.lince.env]\n").unwrap();
            let mut env = json!({});
            for assignment in assignments.lines() {
                let (key, encoded) = assignment.split_once(" = ").unwrap();
                env[key] = serde_json::from_str(encoded)
                    .ok()
                    .expect("Invalid environment string");
            }
            env
        } else {
            let parsed: Value = serde_json::from_str(&config.0)
                .ok()
                .expect("Invalid JSON configuration");
            parsed["mcpServers"]["lince"]["env"].clone()
        };
        clients.push((id, env));
    }
    let read = json!({"record_uid":target});
    let change = |id: &str, read: &Value| {
        json!({"request_id":id,"read_ids":[read["result"]["read_id"]],
        "action":serde_json::to_string(&Action::SetQuantity{target:target.clone(), value:1.}).unwrap()})
    };
    let mut editor = Peer::start(root.path(), &clients[0].1).await;
    let mut monitor = Peer::start(root.path(), &clients[1].1).await;
    let foreign = monitor
        .tool("lince_read_record", json!({"record_uid":private}))
        .await
        .unwrap();
    assert!(foreign["ok"] == false);
    let restricted = monitor
        .tool("lince_read_record", read.clone())
        .await
        .unwrap();
    assert!(restricted["ok"] == true);
    let refused = monitor
        .tool("lince_action", change("refused", &restricted))
        .await;
    assert!(!refused.is_some_and(|r| r["ok"] == true));
    let old = editor
        .tool("lince_read_record", read.clone())
        .await
        .unwrap();
    assert!(old["ok"] == true);
    host.stop_all().await;
    let reopened = Host::open(host.engine.clone(), host.directory.clone())
        .await
        .unwrap();
    let mut editor = Peer::start(root.path(), &clients[0].1).await;
    let stale = editor
        .tool("lince_action", change("stale", &old))
        .await
        .unwrap();
    assert!(stale["ok"] == false);
    let fresh = editor
        .tool("lince_read_record", read.clone())
        .await
        .unwrap();
    let args = change("publish", &fresh);
    let first = editor.tool("lince_action", args.clone()).await.unwrap();
    assert!(first["ok"] == true);
    assert!(
        editor
            .tool("lince_action", args)
            .await
            .is_some_and(|r| r == first)
    );
    assert_eq!(
        store::records::get(&reopened.engine.store.pool, &target)
            .await
            .unwrap()
            .unwrap()
            .quantity_f64(),
        1.
    );
    let mut monitor = Peer::start(root.path(), &clients[1].1).await;
    assert!(
        monitor
            .tool("lince_read_record", read.clone())
            .await
            .is_some_and(|r| r["ok"] == true)
    );
    reopened
        .external_agents(json!({"op":"revoke","id":clients[0].0,"revision":1}))
        .await
        .unwrap();
    assert!(
        !editor
            .tool("lince_read_record", read.clone())
            .await
            .is_some_and(|r| r["ok"] == true)
    );
    assert!(
        monitor
            .tool("lince_read_record", read)
            .await
            .is_some_and(|r| r["ok"] == true)
    );
    reopened.stop_all().await;
}
