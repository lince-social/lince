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

async fn pair(
    host: &Host,
    name: &str,
    toml: bool,
    write: bool,
    record: Option<&str>,
) -> (Value, Value, std::path::PathBuf) {
    let (list, _) = host
        .external_agents(json!({
            "op":"add", "name":name,
            "permissions":{
                "read":true, "write":write, "karma":false, "manage_commands":false,
                "execute_commands":record.is_none(), "records":record.map(|r| vec![r])
            }
        }))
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
        .external_agents(json!({"op":"copy","id":id,"revision":1,"toml":toml}))
        .await
        .unwrap();
    let config = private_config.unwrap();
    let env = if toml {
        let (server, assignments) = config.0.split_once("[mcp_servers.lince.env]\n").unwrap();
        assert!(server.lines().any(|line| line == "command = \"lince\""));
        assert!(
            server
                .lines()
                .any(|line| line == "args = [\"--mcp-stdio\"]")
        );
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
        let server = &parsed["mcpServers"]["lince"];
        assert_eq!(server["command"], "lince");
        assert_eq!(server["args"], json!(["--mcp-stdio"]));
        server["env"].clone()
    };
    assert_eq!(env["LINCE_MCP_PAIRING"], id);
    let socket = utils::instance::control_directory()
        .unwrap()
        .join(format!("{}.sock", id.as_str().unwrap()));
    assert!(socket.exists());
    if let Ok(bytes) = std::env::var("LINCE_MCP_TEST_BYTES") {
        assert_eq!(socket.as_os_str().len(), bytes.parse::<usize>().unwrap());
    }

    (id, env, socket)
}

#[tokio::test]
#[ignore = "Requires the current Lince binary at LINCE_MCP_TEST_BIN and isolated HOME and XDG directories"]
async fn exported_pairings_reconnect_with_fresh_reads_and_revoke_live_clients() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("settings");
    let engine = std::sync::Arc::new(engine::Engine::open_memory().await.unwrap());
    let host = Host::open(engine.clone(), directory.clone()).await.unwrap();
    let create = async |name: &str| engine.act(plain(name), None).await.unwrap().created.unwrap();
    let target = create("round").await;
    let private = create("other").await;
    let mut clients = Vec::new();
    for (name, write) in [("Editor", true), ("Monitor", false)] {
        clients.push(pair(&host, name, write, write, Some(&target)).await);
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
    let (id, _, socket) = &clients[0];
    assert!(!socket.exists());
    std::fs::write(socket, b"occupied").unwrap();
    let reopened = Host::open(engine.clone(), directory)
        .await
        .unwrap();
    let (list, _) = reopened
        .external_agents(json!({"op":"list"}))
        .await
        .unwrap();
    let status = |list: &Value, id: &Value| {
        list.as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == *id)
            .unwrap()
            .clone()
    };
    let blocked = status(&list, id);
    assert_eq!(blocked["listening"], false);
    assert!(blocked["error"].is_string());
    assert_eq!(status(&list, &clients[1].0)["listening"], true);
    for toml in [false, true] {
        assert!(
            reopened
                .external_agents(json!({"op":"copy","id":id,"revision":1,"toml":toml}))
                .await
                .is_err()
        );
    }
    assert_eq!(std::fs::read(socket).unwrap(), b"occupied");
    std::fs::remove_file(socket).unwrap();
    let (list, _) = reopened
        .external_agents(json!({"op":"enable","id":id,"revision":1,"enabled":true}))
        .await
        .unwrap();
    let connected = status(&list, id);
    assert_eq!(connected["listening"], true);
    assert!(connected["error"].is_null());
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
        store::records::get(&engine.store.pool, &target)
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
        .external_agents(json!({"op":"revoke","id":clients[0].0,"revision":2}))
        .await
        .unwrap();
    assert!(!socket.exists());
    assert!(
        !editor
            .tool("lince_read_record", read.clone())
            .await
            .is_some_and(|r| r["ok"] == true)
    );
    assert!(
        monitor
            .tool("lince_read_record", read.clone())
            .await
            .is_some_and(|r| r["ok"] == true)
    );
    reopened
        .external_agents(json!({"op":"revoke","id":clients[1].0,"revision":1}))
        .await
        .unwrap();
    assert!(!clients[1].2.exists());
    assert!(
        !monitor
            .tool("lince_read_record", read)
            .await
            .is_some_and(|r| r["ok"] == true)
    );
    reopened.stop_all().await;
}

#[path = "../../../../../engine/tests/support/karma.rs"]
mod karma;

async fn verify_readings(engine: &engine::Engine, root: &Path, peers: &mut [Peer]) {
    use nucleus::karma::{Cadence, Consequence};

    engine.set_command_directory(root).unwrap();
    let create = async |action| engine.act(action, None).await.unwrap().created.unwrap();
    let signal = create(Action::SaveKarmaCommand {
        target: None,
        expected_revision: None,
        slug: "reader".into(),
        head: "Reader".into(),
        configuration: nucleus::command::Command::Shell {
            script: "cat reading".into(),
        },
        host: None,
        unlimited: false,
    })
    .await;
    let trigger = create(plain("trigger")).await;
    let target = create(plain("result")).await;
    let run = async |id: &str| {
        engine
            .act(
                Action::RunKarmaCommand {
                    command: signal.clone(),
                    request_id: id.into(),
                    numeric: true,
                },
                None,
            )
            .await
            .unwrap();
        engine.run_due_effects().await.unwrap();
    };

    let reading = root.join("reading");
    std::fs::write(&reading, "7").unwrap();
    run("original").await;
    check_readings(peers, &signal, "original", "completed", "7").await;

    let rule = create(Action::CreateRecurrence {
        target,
        consequences: vec![Consequence::SetQuantity { value: None }],
        condition: Some("@trigger * query_command(@reader)".into()),
        gate: Some("!=0".into()),
        carry: Some("value".into()),
        note: None,
        cadence: Cadence::every_days(1),
        anchor_at: Some(nucleus::execution::now().to_rfc3339()),
        request_id: Some(nucleus::new_uid("req")),
    })
    .await;
    engine.append_user(&trigger, 1.0).await.unwrap();
    engine
        .act(
            Action::SetRecurrencePaused {
                recurrence: rule,
                expected_revision: 1,
                request_id: "pause".into(),
                paused: true,
            },
            None,
        )
        .await
        .unwrap();
    engine.run_due_effects().await.unwrap();
    check_readings(peers, &signal, "paused", "cancelled", "7").await;

    std::fs::remove_file(&reading).unwrap();
    run("missing").await;
    check_readings(peers, &signal, "missing", "failed", "7").await;
    std::fs::write(&reading, "23").unwrap();
    run("retry").await;
    check_readings(peers, &signal, "retry", "completed", "23").await;
}

async fn check_readings(peers: &mut [Peer], signal: &str, id: &str, status: &str, sample: &str) {
    let current = status == "completed";
    for peer in peers {
        let inspection = peer
            .tool(
                "lince_action",
                json!({
                    "action": serde_json::to_string(&Action::InspectKarmaCommands).unwrap(),
                    "request_id": format!("inspect-{id}"),
                    "read_ids": []
                }),
            )
            .await
            .unwrap();
        assert_eq!(inspection["ok"], true, "{inspection}");
        let row = &inspection["result"]["data"]["commands"][0];
        let latest = &row["latest_numeric"];
        assert_eq!(row["uid"], signal, "{row}");
        assert_eq!(latest["status"], status, "{row}");
        assert_eq!(row["history"][0]["status"], status);
        assert_eq!(row["history"][0]["request"], latest["request"]);
        assert_eq!(row["sample"], sample);
        assert_eq!(row["sample_stale"], !current);
        assert_eq!(latest["current"], current);
        if current {
            assert_eq!(latest["value"], sample);
        } else {
            assert!(latest["value"].is_null());
        }
        let query = peer.tool("lince_query", json!({"protein":{
            "source":"record", "where":[{"uid_eq":signal}], "fields":["uid","quantity"], "limit":1
        }})).await.unwrap();
        assert_eq!(query["ok"], true, "{query}");
        let record = &query["result"]["rows"][0];
        assert_eq!(record["uid"], signal, "{query}");
        let quantity = &record["quantity"];
        let number = quantity
            .as_f64()
            .or_else(|| quantity.as_str()?.parse().ok());
        assert_eq!(number, Some(sample.parse().unwrap()), "{query}");
    }
}

fn plain(name: &str) -> Action {
    Action::CreateRecord {
        slug: Some(name.into()),
        kind: nucleus::RecordKind::Plain,
        head: name.into(),
        body: String::new(),
        quantity: 0.,
    }
}

#[tokio::test]
#[ignore = "Requires the current Lince binary at LINCE_MCP_TEST_BIN and isolated HOME and XDG directories"]
async fn exported_pairings_report_command_freshness_in_both_clients() {
    let root = tempfile::tempdir().unwrap();
    let engine = std::sync::Arc::new(karma::engine().await);
    let host = Host::open(engine.clone(), root.path().join("settings")).await.unwrap();
    let mut peers = Vec::new();
    for (name, toml) in [("First", true), ("Second", false)] {
        let (_, env, _) = pair(&host, name, toml, false, None).await;
        peers.push(Peer::start(root.path(), &env).await);
    }
    verify_readings(&engine, root.path(), &mut peers).await;
    host.stop_all().await;
}
