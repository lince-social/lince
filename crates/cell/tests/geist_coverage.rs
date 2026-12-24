//! Isolated owner calls through the real Cell. An independently generated
//! index row, a valid Check and a completed owner action are separate facts.
use engine::{Engine, actions::Action, geist::{Intent, Owner}};
use nucleus::geist::{Request, extension::Declaration};
use serde_json::{Value, json};
use std::{collections::BTreeSet, fs::OpenOptions, io::Write, path::PathBuf, sync::Arc};
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "geist_coverage/cases.rs"]
mod cases;
#[path = "geist_coverage/canvas.rs"]
mod canvas;
#[cfg(target_os="linux")]
#[path = "geist_coverage/laboratory.rs"]
mod laboratory;
#[cfg(target_os="linux")]
#[path = "geist_coverage/engineering.rs"]
mod engineering;
#[cfg(target_os="linux")]
#[path = "geist_coverage/model.rs"]
mod model;
#[cfg(target_os="linux")]
#[path = "geist_coverage/site.rs"]
mod site;
#[path = "geist_coverage/graph.rs"]
mod graph;
#[path = "geist_coverage/kernel.rs"]
mod kernel;
#[path = "geist_coverage/management.rs"]
mod management;
#[path = "geist_coverage/media.rs"]
mod media;
#[path = "geist_coverage/records.rs"]
mod records;
#[path = "geist_coverage/edits.rs"]
mod edits;
#[path = "geist_coverage/transfers.rs"]
mod transfers;
#[path = "geist_coverage/projections.rs"]
mod projections;
#[path = "geist_coverage/sync.rs"]
mod sync;
#[path = "geist_coverage/catalogue.rs"]
mod catalogue;
#[path = "geist_coverage/recovery.rs"]
mod recovery;
#[path = "geist_coverage/access.rs"]
mod access;
#[path = "geist_coverage/identity.rs"]
mod identity;
#[path = "geist_coverage/program.rs"]
mod program;
#[path = "geist_coverage/karma.rs"]
mod karma;
#[path = "geist_coverage/frequencies.rs"]
mod frequencies;
#[path = "../../engine/tests/support/karma.rs"]
mod signed_cell;
#[path = "geist_coverage/previews.rs"]
mod previews;
#[path = "geist_coverage/review.rs"]
mod review;
#[path = "geist_coverage/services.rs"]
mod services;
#[path = "geist_coverage/typed.rs"]
mod typed;

async fn host() -> (Arc<Engine>, tempfile::TempDir) {
    let root = tempfile::tempdir().unwrap();
    let engine = Arc::new(Engine::open_memory().await.unwrap());
    cell::geist::install(&engine, "private".into(), root.path().to_owned()).unwrap();
    (engine, root)
}

async fn send(engine: &Engine, value: Value) -> Result<Value,String> {
    let request: Request = serde_json::from_value(value).map_err(|e| e.to_string())?;
    engine.geist(None, request).await.map_err(|e| e.to_string())
}

// Never report a receipt from a partially run group. A panic is terminal
// for that group and for this test, but its siblings still get exercised.
async fn isolate<T>(
    failures:&mut Vec<String>, name:&str, work:impl std::future::Future<Output=T>,
)->Option<T> {
    use futures::FutureExt;
    use std::time::{Duration, Instant};
    // Each named group gets a separate deadline. Per-declaration checks
    // share this protection but are only logged on failure or a slow call.
    let started = Instant::now();
    let group = !name.contains('/');
    if group { eprintln!("Owner group {name} started"); }
    let task = std::panic::AssertUnwindSafe(Box::pin(work)).catch_unwind();
    let result = tokio::time::timeout(Duration::from_secs(600), task).await;
    let elapsed = started.elapsed();
    let reason = match result {
        Ok(Ok(value)) => {
            if group || elapsed >= Duration::from_secs(5) {
                eprintln!("Owner group {name} passed in {elapsed:.2?}");
            }
            return Some(value);
        }
        Ok(Err(panic)) => panic.downcast_ref::<&str>().copied()
            .or_else(||panic.downcast_ref::<String>().map(String::as_str))
            .unwrap_or("non-text panic").to_owned(),
        Err(_) => "owner operation exceeded 10 minutes".to_owned(),
    };
    eprintln!("Owner group {name} failed after {elapsed:.2?} - {reason}");
    failures.push(format!("{name}: {reason}"));
    None
}

// Keep the private service path runnable without the larger physics,
// collaboration and knowledge fixtures, particularly after a host change.
async fn reviewed_service_forms_reach_local_hosts_only() {
    // Cell's data root is fixed for the lifetime of the process. Give
    // this independent test a separate process, just like the PTY case.
    let result = std::process::Command::new(std::env::current_exe().unwrap())
        .arg("--private-service-forms").status().unwrap();
    assert!(result.success(), "Private service exercise failed: {result}");
}

async fn service_forms_child() {
    let root = tempfile::tempdir().unwrap();
    let mut receipts = management::Receipts::new();
    let mut failures = Vec::new();
    Box::pin(services::exercise(
        &mut receipts,
        root.path().join("services"),
        &mut failures,
    ))
    .await;
    assert!(failures.is_empty(), "{failures:?}");
    for key in [
        "services.fiote/AgentPermission",
        "services.fiote/AssistantSend",
        "services.fiote/ThreadProject",
        "services.connections/select",
        "services.speech/ListeningSegment",
        "services.voice/Speak",
        "services.command/history",
    ] {
        assert!(receipts.contains_key(key), "Missing delivery {key}");
    }
}

async fn drives_independent_native_contracts_and_records_exact_owner_receipts() {
    let (engine, home) = host().await;
    let path = std::env::var_os("LINCE_GEIST_COVERAGE_CASES")
        .map(PathBuf::from).unwrap_or_else(|| home.path().join("cases.jsonl"));
    let out = OpenOptions::new().write(true).create_new(true).open(&path).unwrap();
    let mut output = std::io::BufWriter::new(out);
    let report = send(&engine,json!({"do":"coverage"})).await.unwrap();
    // Keep contract diagnostics even if a subsequent owner fixture fails.
    let contracts=OpenOptions::new().write(true).create_new(true)
        .open(path.with_extension("contracts.json")).unwrap();
    serde_json::to_writer(contracts,&report["families"]).unwrap();
    let inventory = &report["inventory"];
    let seed = engine.act(Action::CreateRecord {
        slug: Some("receipt-sample".into()), kind: nucleus::RecordKind::Plain, head: "Receipt sample".into(),
        body: String::new(), quantity: 4.0,
    }, None).await.unwrap().created.unwrap();
    let mut query = json!({"limit":64,"inventory":inventory});
    let mut keys = BTreeSet::new();
    let mut deployments = BTreeSet::new();
    let mut direct = 0;
    let mut invalid = Vec::new();
    for (family,row) in report["families"].as_object().unwrap() {
        if row["status"]!="unavailable" &&
            (row["status"]!="described" || row["field_comparison"]["unresolved"]!=0) {
            invalid.push(format!("Family {family} status {} fields {} missing {}",
                row["status"],row["field_comparison"],row["unmatched"]));
        }
    }
    let mut approvals = cases::Coverage::default();
    let principal=isolate(&mut invalid,"principal",review::Principal::create(&engine)).await;
    let mut supervisor=isolate(&mut invalid,"supervisor",management::exercise()).await.unwrap_or_default();
    let mut extension=isolate(&mut invalid,"extensions",extension_receipts()).await.unwrap_or_default();
    let mut parameters=management::Receipts::new();
    macro_rules! group {
        ($name:ident, $out:ident, $work:expr) => {{
            let result=isolate(&mut invalid,stringify!($name),async {
                let mut $out=management::Receipts::new();
                $work;
                $out
            }).await;
            if let Some(receipts)=result {
                for (key,proof) in receipts {
                    if parameters.insert(key.clone(),proof).is_some() {
                        invalid.push(format!("Duplicate owner proof for {key}"));
                    }
                }
            }
        }};
    }
    group!(records,out,out.extend(Box::pin(records::exercise()).await));
    group!(command_definitions,out,Box::pin(edits::commands(&mut out)).await);
    group!(scalar_edits,out,Box::pin(edits::scalar(&mut out)).await);
    group!(record_text,out,Box::pin(edits::text(&mut out)).await);
    group!(work_edits,out,Box::pin(edits::work(&mut out)).await);
    group!(board_edits,out,Box::pin(edits::messages(&mut out)).await);
    group!(assertion_edits,out,Box::pin(edits::assertions(&mut out)).await);
    group!(draft_edits,out,Box::pin(edits::draft(&mut out)).await);
    group!(custom_component,out,Box::pin(edits::component(&mut out)).await);
    group!(extension_edits,out,Box::pin(edits::extensions(&mut out)).await);
    #[cfg(target_os="linux")]
    group!(train_request,out,Box::pin(management::laboratory_request(&mut out,"train")).await);
    #[cfg(target_os="linux")]
    group!(model_request,out,Box::pin(management::laboratory_request(&mut out,"model")).await);
    #[cfg(target_os="linux")]
    group!(site_request,out,Box::pin(management::laboratory_request(&mut out,"site")).await);
    group!(terms,out,Box::pin(transfers::terms(&mut out)).await);
    group!(places,out,Box::pin(projections::places(&mut out)).await);
    group!(calendar,out,Box::pin(projections::calendar(&mut out)).await);
    group!(ledger,out,Box::pin(projections::ledger(&mut out)).await);
    group!(sync,out,Box::pin(sync::exercise(&mut out)).await);
    group!(sync_record_previews,out,Box::pin(sync::record_previews(&mut out)).await);
    group!(vocabulary,out,Box::pin(catalogue::vocabulary(&mut out)).await);
    group!(publication,out,Box::pin(catalogue::publication(&mut out)).await);
    group!(sand,out,Box::pin(catalogue::sand(&mut out)).await);
    group!(food,out,Box::pin(catalogue::food(&mut out)).await);
    group!(recovery,out,Box::pin(recovery::exercise(&mut out)).await);
    group!(permissions,out,Box::pin(access::permissions(&mut out)).await);
    group!(identity,out,Box::pin(identity::exercise(&mut out)).await);
    group!(trust_claims,out,Box::pin(identity::nested::claims(&mut out)).await);
    group!(trust_recipes,out,Box::pin(identity::nested::recipes(&mut out)).await);
    group!(trust_custody,out,Box::pin(identity::nested::custody(&mut out)).await);
    group!(trust_serving,out,Box::pin(identity::nested::serving(&mut out)).await);
    group!(trust_remote,out,Box::pin(identity::nested::peers::inspect(&mut out)).await);
    group!(trust_original,out,Box::pin(identity::nested::peers::custody_original(&mut out)).await);
    group!(receipt_delivery,out,Box::pin(identity::nested::delivery(&mut out)).await);
    group!(people,out,Box::pin(access::people(&mut out)).await);
    group!(visibility,out,Box::pin(access::visibility(&mut out)).await);
    group!(predicates,out,Box::pin(transfers::predicates(&mut out)).await);
    group!(previews,out,Box::pin(transfers::previews(&mut out)).await);
    group!(typed,out,out.extend(typed::exercise()));
    group!(media,out,media::exercise(&mut out));
    group!(graph,out,graph::exercise(&mut out));
    group!(sources,out,program::sources(&mut out));
    group!(controls,out,program::controls(&mut out));
    group!(candidates,out,program::candidates(&mut out));
    group!(karma_inputs,out,Box::pin(karma::inputs(&mut out)).await);
    group!(karma_routing,out,Box::pin(karma::routing(&mut out)).await);
    group!(quantity_preview,out,Box::pin(karma::quantity_preview(&mut out)).await);
    group!(karma_signal,out,Box::pin(karma::signal(&mut out)).await);
    #[cfg(target_os = "linux")]
    group!(terminal,out,Box::pin(services::pty::exercise(&mut out)).await);
    group!(record_move,out,Box::pin(previews::record_move(&mut out)).await);
    group!(instinct,out,previews::instinct(&mut out).await);
    group!(frequencies,out,Box::pin(frequencies::exercise(&mut out)).await);
    group!(karma_schedule,out,Box::pin(karma::schedule(&mut out)).await);
    #[cfg(target_os="linux")]
    group!(karma_laboratory,out,Box::pin(karma::laboratory(&mut out)).await);
    group!(canvas,out,Box::pin(canvas::exercise(&mut out)).await);
    #[cfg(target_os="linux")]
    group!(laboratory,out,Box::pin(laboratory::exercise(&mut out)).await);
    #[cfg(target_os="linux")]
    group!(engineering,out,Box::pin(engineering::exercise(&mut out)).await);
    #[cfg(target_os="linux")]
    group!(model,out,Box::pin(model::exercise(&mut out)).await);
    #[cfg(target_os="linux")]
    group!(site,out,Box::pin(site::exercise(&mut out)).await);
    let mut transport_failures=Vec::new();
    group!(services,out,Box::pin(services::exercise(&mut out,home.path().join("services"),
        &mut transport_failures)).await);
    invalid.extend(transport_failures);
    let discover = |query:Value| json!({"do":"discover","owner":"native","query":query});
    let verification = std::time::Instant::now();
    while !query.is_null() {
        let page = send(&engine, discover(query)).await.unwrap();
        assert_eq!(page["inventory"], *inventory);
        let rows = page["entries"].as_array().unwrap();
        assert!(!rows.is_empty());
        for row in rows {
            let key = row["key"].as_str().unwrap();
            let family = row["family"].as_str().unwrap();
            let member = row["declaration"].as_str().unwrap();
            assert!(keys.insert(key.to_owned()));
            let mut scopes = BTreeSet::new();
            for scope in row["deployments"].as_array().unwrap() {
                assert!(deployments.insert(scope["id"].as_str().unwrap().to_owned()));
                scopes.insert(scope["id"].as_str().unwrap());
            }
            assert!(!scopes.is_empty());
            let routes = row["routes"].as_array().unwrap();
            assert!(!routes.is_empty());
            for route in routes {
                let supported = route["clients"].as_array().unwrap().iter()
                    .map(|v| v.as_str().unwrap()).collect::<BTreeSet<_>>();
                assert_eq!(supported, scopes);
            }
            let mut select = json!({"key":key, "inventory":inventory, "family":family, "member":member});
            let positive = send(&engine, discover(select.clone())).await
                .is_ok_and(|r| r["entries"].as_array().is_some_and(|a| a.len()==1 && a[0] == *row));
            select["key"] = json!(format!("{key}-invalid"));
            let refusal = send(&engine, discover(select)).await.is_err();
            if !positive || !refusal || row["source_linked"] != true {
                invalid.push(format!("{family}::{member}"));
            }
            let label=format!("{family}/{member}");
            let validation=isolate(&mut invalid,&label,approvals.check(&engine,row)).await.unwrap_or_default();
            let result = if let Some(proof) = parameters.remove(&label) {
                Ok(proof)
            } else if family=="owner-modes" || family=="geist" && matches!(member,"register-owner"|"withdraw-owner") {
                extension.remove(member).ok_or_else(||"No direct extension exercise for this member".to_owned())
            } else if family == "geist" {
                supervisor.remove(member).ok_or_else(||"No direct supervisor receipt for this request".to_owned())
            } else if (family=="engine" || family.starts_with("engine."))
                && !matches!(member, "set-quantity" | "set-quantity-exact" | "add-quantity"
                    | "add-quantity-exact" | "inspect-canvases" | "inspect-karma-commands"
                    | "roster-status" | "mailbox-saved-status" | "mailbox-outbound") {
                let tag = page["routes"][family]["tag"].as_str();
                if let Some(principal)=&principal {
                    isolate(&mut invalid,&label,review::exercise(&engine,&seed,principal,row,tag))
                        .await.unwrap_or_else(||Err("Action fixture panicked".into()))
                } else {
                    Err("Missing private principal".into())
                }
            } else {
                isolate(&mut invalid,&label,cases::exercise(&engine,&seed,family,member))
                    .await.unwrap_or_else(||Err("Owner fixture panicked".into()))
            };
            let (owner, gap) = match result {
                Ok(evidence) => {
                    direct += 1;
                    (json!({"positive":true,"refusal":true,"evidence":evidence}), Value::Null)
                }
                Err(why) => {
                    // Prototype commands run entirely in the engineering worker.
                    // A missing receipt here cannot be supplied by the desktop.
                    if (cfg!(target_os = "linux") && family == "ecad-prototype")
                        || why.starts_with("fixture failed")
                    {
                        invalid.push(format!("{family}/{member}: {why}"));
                    }
                    (json!({"positive":false,"refusal":false,"evidence":null}),json!(why))
                }
            };
            let record = json!({"key":key,"inventory":inventory,"family":family,"member":member,
                "cases":row["expected_cases"], "contract":{"positive":positive,"refusal":refusal},
                "owner":owner, "validation":validation, "gap":gap});
            writeln!(output,"{record}").unwrap();
        }
        output.flush().unwrap();
        eprintln!("Native coverage processed {} declarations in {:.2?}", keys.len(), verification.elapsed());
        query = page["next_query"].clone();
    }
    output.flush().unwrap();
    let failures=OpenOptions::new().write(true).create_new(true)
        .open(path.with_extension("failures.json")).unwrap();
    serde_json::to_writer(failures,&invalid).unwrap();
    assert!(direct > 0);
    assert!(supervisor.is_empty(), "Supervisor exercises absent from the source inventory");
    assert!(extension.is_empty(), "Extension exercises absent from the source inventory");
    assert!(parameters.is_empty(),"Typed fixtures absent from source inventory {:?}",parameters.keys());
    assert_eq!(keys.len() as u64, report["declared"].as_u64().unwrap());
    assert!(invalid.is_empty(), "Missing handler, invalid contract or failed receipt: {invalid:?}");
}

struct Probe(AtomicU64);
#[async_trait::async_trait]
impl Owner for Probe {
    async fn handle(&self, actor: Option<&str>, intent: Intent) -> Result<Value,String> {
        if actor.is_some() { return Err("Private probe".into()); }
        match intent {
            Intent::Describe(_) => Ok(json!({"version":3,"members":["sample","set","switch-hit"]})),
            Intent::Discover(_) => Ok(json!({"subjects":["port-a"]})),
            Intent::Read(call) if call.member == "switch-hit" => Ok(if call.subject == "port-a" {
                json!({"incarnation":"port-a-1","events":["pressed"]})
            } else {
                json!({"events":["pressed","pressed"]})
            }),
            Intent::Read(call) if call.subject == "port-a" => Ok(json!(self.0.load(Ordering::Acquire))),
            Intent::Check(call) if call.subject == "port-a" => Ok(json!({"guard":"port-a","review":false})),
            Intent::Apply { call, guard, .. } if guard == "port-a" => {
                let level = call.args["level"].as_u64().ok_or("Missing level")?;
                self.0.store(level,Ordering::Release);
                Ok(json!(level))
            }
            Intent::Release(_) => Ok(Value::Null),
            _ => Err("Missing subject".into()),
        }
    }
}

async fn dynamic_owner_must_match_its_declaration_and_withdraw_under_live_identity() {
    assert_eq!(extension_receipts().await.len(),5);
}

async fn extension_receipts() -> management::Receipts {
    let (engine, _home) = host().await;
    let probe = Arc::new(Probe(AtomicU64::new(7)));
    let lease = engine.behaviors.attach("measured".into(),probe.clone()).unwrap();
    let contract = json!({"domain":{"integer":{"min":0,"max":10}},"meaning":"level","delivery":"value"});
    let declaration = json!({"version":3,"owner":"measured","subject_kind":"port","deployment":"private",
        "members":[{"member":"sample","kind":"read","authority":"private","recovery":"read again",
            "reference":"dial","handler":"probe::sample","positive_case":"sample","refusal_case":"retired","output":contract},
            {"member":"set","kind":"action","authority":"private","recovery":"reset","review":true,
            "reference":"knob","handler":"probe::set","positive_case":"set","refusal_case":"outside",
            "inputs":{"level":contract},"output":contract},
            {"member":"switch-hit","kind":"event","authority":"private","recovery":"release",
            "reference":"switch","handler":"probe::edge","positive_case":"edge","refusal_case":"duplicate",
            "output":{"domain":{"object":{"down":"boolean"}},"meaning":"edge","delivery":"event"}}]});
    let before = send(&engine,json!({"do":"coverage"})).await.unwrap();
    let identity = &before["extensions"]["measured"]["attachment"];
    assert_eq!(before["extensions"]["measured"]["registration"], "unreviewed");
    let register = |decl:Value| json!({"do":"register-owner","declaration":decl,"attachment":identity});
    for path in ["/version","/members/0/member","/members/1/inputs/level/domain/integer/min"] {
        let mut invalid = declaration.clone();
        *invalid.pointer_mut(path).unwrap() = if path.ends_with("member") {json!("set")} else {json!(11)};
        assert!(send(&engine,register(invalid)).await.is_err());
    }
    assert!(engine::operation_origin::fiote("operator","chat",
        send(&engine,register(declaration.clone()))).await.is_err());
    let published = send(&engine,register(declaration.clone())).await.unwrap();
    assert_ne!(published["attachment"], *identity);
    assert!(send(&engine,register(declaration.clone())).await.is_err());
    let page = send(&engine,json!({"do":"discover","owner":"native",
        "query":{"extension":"measured","limit":1}})).await.unwrap();
    assert_eq!(page["entries"][0]["declaration"],"sample");
    let read = json!({"do":"read","call":{"owner":"measured","version":3,"member":"sample","subject":"port-a"}});
    assert_eq!(send(&engine,read.clone()).await.unwrap(),7);
    let mut edge = read.clone();
    edge["call"]["member"] = json!("switch-hit");
    let guard=send(&engine,edge.clone()).await.unwrap();
    assert_eq!(guard["events"], json!(["pressed"]));
    let source=edge["call"].clone();
    edge["call"]["subject"] = json!("invalid");
    assert!(send(&engine,edge).await.is_err());
    let raised = engine.act(Action::CreateRecord {
        slug:None, kind:nucleus::RecordKind::Plain, head:"Event count".into(),
        body:String::new(),quantity:0.,
    },None).await.unwrap().created.unwrap();
    let mut graph=json!(nucleus::geist::graph::Graph::direct());
    graph["trigger"]=json!({"source":"button","event":"pressed","max_age_ms":5000,
        "fields":{"down":"boolean"}});
    let triggered=json!({"name":"Count registered events","reads":{"button":source},
        "runtime":{"graph":graph},"budget_ms":5000,"actions":[{"call":{
            "owner":"engine","version":1,"member":"add-quantity","subject":raised,
            "args":{"delta":1.0}}}]});
    let binding=send(&engine,json!({"do":"install","draft":triggered})).await.unwrap()["binding"].clone();
    send(&engine,json!({"do":"change","binding":binding,"change":"enable"})).await.unwrap();
    let emitter=lease.emitter();
    let capture=|value:Value|emitter.capture(serde_json::from_value(source.clone()).unwrap(),
        guard.clone(),"pressed",json!({"down":value})).unwrap();
    let rejected=emitter.deliver(&engine,capture(json!(1))).await.unwrap();
    assert!(rejected[0]["refused"].is_string());
    let pulse=emitter.deliver(&engine,capture(json!(true))).await.unwrap();
    assert_eq!(pulse[0]["status"],"committed");
    assert_eq!(store::records::quantity(&engine.store.pool,&raised).await.unwrap().unwrap().to_f64(),1.);
    let delayed=capture(json!(true));
    send(&engine,json!({"do":"change","binding":binding,"change":"release"})).await.unwrap();
    let offer = |amount| json!({"do":"offer","write":true,"call":{"owner":"measured","version":3,
        "member":"set","subject":"port-a","args":{"level":amount}}});
    assert_eq!(send(&engine,offer(10)).await.unwrap()["review"],true);
    assert!(send(&engine,offer(11)).await.is_err());
    let withdraw = json!({"do":"withdraw-owner","owner":"measured","attachment":published["attachment"]});
    let draft=json!({"name":"Scoped port","runtime":"rule","reads":{},"budget_ms":30000,
        "actions":[{"call":offer(10)["call"],"slots":{}}]});
    let id=send(&engine,json!({"do":"install","draft":draft})).await.unwrap()["binding"].clone();
    send(&engine,json!({"do":"change","binding":id,"change":"enable"})).await.unwrap();
    assert!(send(&engine,withdraw.clone()).await.is_err());
    let proposal=send(&engine,json!({"do":"invoke","binding":id,"ticket":"set","review":true})).await.unwrap();
    assert_eq!(proposal["status"],"proposed");
    assert_eq!(probe.0.load(Ordering::Acquire),7);
    let result=send(&engine,json!({"do":"review","binding":id,"ticket":"set","accept":true})).await.unwrap();
    assert_eq!(result["status"],"committed");
    assert_eq!(probe.0.load(Ordering::Acquire),10);
    assert_eq!(send(&engine,read.clone()).await.unwrap(),10);
    send(&engine,json!({"do":"change","binding":id,"change":"release"})).await.unwrap();
    send(&engine,withdraw.clone()).await.unwrap();
    assert!(send(&engine,read.clone()).await.is_err());
    let manifest: Declaration = serde_json::from_value(declaration).unwrap();
    let _new = engine.behaviors.attach_declared(manifest,probe).await.unwrap();
    drop(lease);
    assert!(emitter.deliver(&engine,delayed).await.is_err());
    assert!(send(&engine,withdraw).await.is_err());
    assert!(send(&engine,json!({"do":"discover","owner":"native","query":page["next_query"]})).await.is_err());
    assert_eq!(send(&engine,read).await.unwrap(),10);
    management::Receipts::from([
        ("register-owner".to_owned(),json!({"rotated":true,"refusal":"stale attachment and mismatched declaration"})),
        ("withdraw-owner".to_owned(),json!({"withdrawn":true,"refusal":"active binding and replacement owner"})),
        ("read".to_owned(),json!({"before":7,"after":10,"refusal":"withdrawn handler"})),
        ("event".to_owned(),json!({"events":["pressed"],"refusal":"duplicate guard entries, wrong payload and retired source",
            "effects":1,"receipt":nucleus::json::sha256_hex(&pulse).unwrap()})),
        ("action".to_owned(),json!({"requested":10,"measured":10,"refusal":"out of range",
            "receipt":nucleus::json::sha256_hex(&result).unwrap()})),
    ])
}

// Launcher::this_program starts this same binary as a bounded worker.
// Enter the child protocol before creating a runtime, just as Lince does.
fn main() -> std::process::ExitCode {
    use std::process::ExitCode;
    if std::env::args().nth(1).as_deref() == Some("--private-service-forms") {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(service_forms_child());
        return ExitCode::SUCCESS;
    }
    #[cfg(target_os="linux")]
    if std::env::args().nth(1).as_deref() == Some(services::login::CHILD) {
        services::login::child();
        return ExitCode::SUCCESS;
    }
    #[cfg(target_os="linux")]
    if std::env::args().nth(1).as_deref() == Some(lince_worker::CHILD_COMMAND) {
        return lince_worker::child::main_with(lince_laboratory::METHODS);
    }
    #[cfg(target_os = "linux")]
    if std::env::args().nth(1).as_deref() == Some(services::pty::CHILD) {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(services::pty::child());
        return ExitCode::SUCCESS;
    }
    if std::env::args().nth(1).as_deref() == Some(previews::INSTINCT_CHILD) {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(previews::instinct_child());
        return ExitCode::SUCCESS;
    }
    let args:Vec<_> = std::env::args().skip(1).collect();
    let mut filters = Vec::new();
    let mut skip = Vec::new();
    let mut fields = args.iter();
    while let Some(arg) = fields.next() {
        match arg.as_str() {
            "--skip" => skip.extend(fields.next()),
            "--test-threads" | "--format" | "--color" | "--logfile" => { fields.next(); }
            _ if !arg.starts_with('-') => filters.push(arg),
            _ => (),
        }
    }
    let exact = args.iter().any(|a| a == "--exact");
    let list = args.iter().any(|a| a == "--list");
    let ignored = args.iter().any(|a| a == "--ignored");
    let mut filtered = 0;
    let mut passed = 0;
    let mut failed = 0;
    macro_rules! exercise {
        ($test:ident) => {{
            let name = stringify!($test);
            let matches = |p:&&String| if exact {name == p.as_str()} else {name.contains(p.as_str())};
            if ignored || !filters.is_empty() && !filters.iter().any(matches) || skip.iter().any(matches) {
                filtered += 1;
            } else if list {
                println!("{name}: test");
            } else {
                let result = std::thread::Builder::new().name(name.to_owned()).stack_size(32 << 20)
                    .spawn(|| {
                        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
                        rt.block_on($test())
                    }).unwrap().join();
                if result.is_ok() {
                    passed += 1;
                    println!("test {name} ... ok");
                } else {
                    failed += 1;
                    println!("test {name} ... FAILED");
                }
            }
        }};
    }
    exercise!(reviewed_service_forms_reach_local_hosts_only);
    exercise!(drives_independent_native_contracts_and_records_exact_owner_receipts);
    exercise!(dynamic_owner_must_match_its_declaration_and_withdraw_under_live_identity);
    let verdict = if failed == 0 { "ok" } else { "FAILED" };
    if !list {
        println!("test result: {verdict}. {passed} passed; {failed} failed; 0 ignored; 0 measured; {filtered} filtered out");
    }
    if failed == 0 { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}
