//! Drive the installed Cell through real owner leases. The owner intentionally
//! rejects one destination before application in the recovery fixture.
use super::*;
use engine::geist::{Intent,Owner};
use nucleus::geist::graph::Graph;
use std::sync::{Mutex,atomic::{AtomicBool,Ordering}};

#[derive(Default)]
struct Hinge {
    applied: Mutex<Vec<(String,String)>>,
    fail: AtomicBool,
}

fn guard()->Value { json!({"events":["activated"],"instance":"sample"}) }

#[async_trait::async_trait]
impl Owner for Hinge {
    async fn handle(&self, _:Option<&str>, intent:Intent)->Result<Value,String> {
        match intent {
            Intent::Describe(_) | Intent::Discover(_) => Ok(json!({"member":"hinge","units":"N m s"})),
            Intent::Check(_) => Ok(json!({"guard":guard(),"review":false})),
            Intent::Read(_) => Ok(guard()),
            Intent::Release(_) => Ok(Value::Null),
            Intent::Apply{call,ticket,..} => {
                if call.subject=="right" && self.fail.swap(false,Ordering::SeqCst) {
                    return Err("Owner disconnected before commit".into());
                }
                let mut list=self.applied.lock().unwrap();
                if list.iter().any(|(_,id)| id==&ticket) { return Err("Repeated effect".into()); }
                list.push((call.subject,ticket.clone()));
                Ok(json!({"key":ticket,"applied":true}))
            }
        }
    }
}

fn hinge(name:&str)->Value {
    json!({"call":{"owner":"jig","member":"impulse","subject":name,"version":1,"args":{"value":0.2}}})
}

async fn enable(ctx:&Context<'_>,draft:Value)->Revision {
    let saved=ctx.install(serde_json::from_value(draft).unwrap(),None).await.unwrap();
    let binding:Revision=serde_json::from_value(saved["binding"].clone()).unwrap();
    ctx.change(binding.clone(),Change::Enable).await.unwrap();
    binding
}

#[tokio::test]
async fn mounted_event_is_one_decision() {
    let root=tempfile::tempdir().unwrap();
    let engine=Arc::new(Engine::open_memory().await.unwrap());
    let host=prepare(&engine,"cell".into(),root.path().into()).unwrap();
    let ctx=host.context(&engine,None).unwrap();
    let hinge_owner=Arc::new(Hinge::default());
    let lease=engine.behaviors.attach("jig".into(),hinge_owner.clone()).unwrap();
    let emit=lease.emitter();
    let mut graph=json!(Graph::direct());
    graph["trigger"]=json!({"source":"button","event":"activated","max_age_ms":10000,
        "fields":{"note":{"text":{"bytes":80}}}});
    let source=json!({"owner":"jig","member":"event","subject":"button","version":1,"part":["go"]});
    let id=enable(&ctx,json!({"name":"Act once","runtime":{"graph":graph},"budget_ms":10000,
        "reads":{"button":source},"actions":[hinge("left")]})).await;
    assert!(emit.listens(&engine,"button"));
    let payload=json!({"note":"private sample for this decision"});
    let capture=||emit.capture(serde_json::from_value(source.clone()).unwrap(),guard(),"activated",payload.clone()).unwrap();
    let first=capture();
    let mut duplicate=capture();
    duplicate.at_ms=first.at_ms;
    duplicate.occurrence.clone_from(&first.occurrence);
    let a=emit.deliver(&engine,first).await.unwrap();
    assert_eq!(a[0]["status"],"committed","{a}");
    let b=emit.deliver(&engine,duplicate).await.unwrap();
    assert_eq!(a[0]["ticket"],b[0]["ticket"]);
    let key=a[0]["ticket"].as_str().unwrap();
    let record=ctx.replay(&id,key).unwrap();
    assert!(record["matches"].is_null());
    assert!(!record.to_string().contains("private sample"));
    assert_eq!(hinge_owner.applied.lock().unwrap().len(),1);
    assert!(ctx.invoke(id.clone(),"manual".into(),json!({}),false,None).await.is_err());
    let late=capture();
    ctx.change(id,Change::Release).await.unwrap();
    assert!(!emit.listens(&engine,"button"));
    drop(lease);
    assert!(emit.deliver(&engine,late).await.is_err());
}

#[tokio::test]
async fn private_native_pulses_recover_dispatch_without_repeating_the_effect() {
    use engine::actions::Action;
    use nucleus::{DecimalValue, RecordKind};

    let root = tempfile::tempdir().unwrap();
    let engine = Arc::new(Engine::open_memory().await.unwrap());
    let host = prepare(&engine, "cell".into(), root.path().into()).unwrap();
    let ctx = host.context(&engine, None).unwrap();
    let counter = engine.act(Action::CreateRecord {
        slug: None, kind: RecordKind::Plain, head: "Pulses".into(), body: String::new(), quantity: 0.,
    }, None).await.unwrap().created.unwrap();
    let level = || store::facts::level(&engine.store.pool, &counter);
    let lease = engine.behaviors.attach("jig".into(), Arc::new(Hinge::default())).unwrap();
    let emit = lease.emitter();
    let source = json!({"owner":"jig","member":"event","subject":"button","version":1,"part":["go"]});
    let mut graph = json!(Graph::direct());
    graph["trigger"] = json!({"source":"button","event":"activated","max_age_ms":10000,
        "fields":{"note":{"text":{"bytes":128}}}});
    let id = enable(&ctx, json!({"name":"Count pulses","runtime":{"graph":graph},"budget_ms":10000,
        "reads":{"button":source},"actions":[{"call":{"owner":"engine","member":"add-quantity",
            "version":1,"subject":counter,"args":{"delta":1.0}}}]})).await;
    let initial = ctx.store.get(&id).unwrap();
    assert_eq!(initial.sequence, 0);
    let binding = ctx.store.folder(&id.uid);
    assert!(binding.join("sequence").is_dir());
    assert!(binding.join("history").join(id.revision.to_string()).is_dir());
    let marker = nucleus::new_uid("private");
    let capture = || emit.capture(serde_json::from_value(source.clone()).unwrap(),
        guard(), "activated", json!({"note":marker})).unwrap();
    let first = capture();
    let duplicate = || {
        let mut copy = capture();
        copy.at_ms = first.at_ms;
        copy.occurrence.clone_from(&first.occurrence);
        copy
    };
    let (again, interrupted) = (duplicate(), duplicate());
    let receipt = emit.deliver(&engine, first).await.unwrap();
    assert_eq!(receipt[0]["status"], "committed", "{receipt}");
    assert_eq!(emit.deliver(&engine, again).await.unwrap(), receipt);
    assert_eq!(level().await.unwrap(), DecimalValue::from_integer(1));
    let ticket = receipt[0]["ticket"].as_str().unwrap();
    let mut trace = ctx.store.trace(&id, ticket).unwrap().unwrap();
    assert!(trace.ephemeral && trace.admitted && trace.event.is_null() && trace.reads.is_empty());
    assert_eq!(trace.effects, vec![Value::Null]);
    assert_eq!(trace.children.len(), 1);
    assert_eq!(trace.children[0].attempts.len(), 1);
    assert_eq!(trace.children[0].receipt, Some(0));

    // Reopen the earlier two-file format first. It has the index and
    // dispatching receipt but no dedicated slot.
    let receipts = binding.join("history").join(id.revision.to_string());
    let intent = receipts.join("event-intent");
    let sealed = std::fs::read(&intent).unwrap();
    assert!(!sealed.is_empty());
    std::fs::remove_file(&intent).unwrap();
    trace.status = "dispatching".into();
    trace.effects.clear();
    trace.children[0].receipt = None;
    ctx.store.record(&trace).unwrap();
    ctx.store.save(&initial).unwrap();
    assert_eq!(ctx.store.get(&id).unwrap().pending.as_deref(), Some(ticket));

    // Interrupt the single-action path after its owner effect, before
    // writing either the ordinary history receipt or the sequence index.
    let receipt_path = receipts.join(nucleus::fact::sha256_hex(ticket.as_bytes()));
    let first_index = binding.join("sequence/1");
    std::fs::remove_file(&receipt_path).unwrap();
    std::fs::remove_file(&first_index).unwrap();
    std::fs::write(&intent, &sealed).unwrap();
    ctx.store.prepare_events(&id).unwrap();
    assert_eq!(std::fs::read(&intent).unwrap(), sealed);
    let recovered = ctx.store.get(&id).unwrap();
    assert_eq!(recovered.pending.as_deref(), Some(ticket));
    assert_eq!(recovered.sequence, 1);
    assert_eq!(recovered.progress.observation, 1);
    assert!(recovered.progress.effects.is_empty());
    assert!(!ctx.store.get_for_adoption(&id).unwrap().1);
    assert_eq!(ctx.store.list().unwrap(), json!([recovered.summary()]));
    let history = ctx.store.history(&recovered, 0).unwrap();
    assert_eq!(history[0]["uncertain_destination"], trace.children[0].key);
    // An abandoned reservation for the same sequence cannot hide it.
    let mut abandoned = trace.clone();
    abandoned.ticket = "event:abandoned".into();
    ctx.store.reserve_index(&abandoned).unwrap();
    assert_eq!(ctx.store.get(&id).unwrap().pending.as_deref(), Some(ticket));
    assert!(ctx.store.trace(&id, &abandoned.ticket).unwrap().is_none());
    let blocked = emit.deliver(&engine, interrupted).await.unwrap();
    assert!(blocked[0]["refused"].as_str().unwrap().contains("requires reconciliation"));
    assert_eq!(level().await.unwrap(), DecimalValue::from_integer(1));
    let confirmed = ctx.reconcile(id.clone(), ticket.into(), true, "Checked the counter".into()).unwrap();
    assert_eq!(confirmed["status"], "committed");
    assert!(receipt_path.exists());
    assert_eq!(archive::load::<(Revision, String)>(&first_index).unwrap(),
        Some((id.clone(), ticket.to_owned())));
    assert!(ctx.store.get_for_adoption(&id).unwrap().1);

    // Crash after the terminal receipt and once more after its successor.
    // Reserving the successor must first checkpoint the recovered head.
    ctx.store.save(&initial).unwrap();
    assert!(!ctx.store.get_for_adoption(&id).unwrap().1);
    let checkpoint = ctx.store.before_reservation(&id).unwrap();
    assert_eq!(checkpoint.sequence, 1);
    assert!(ctx.store.get_for_adoption(&id).unwrap().1);
    let next = emit.deliver(&engine, capture()).await.unwrap();
    assert_eq!(next[0]["status"], "committed", "{next}");
    assert_eq!(next[0]["effects"], 1);
    assert_ne!(next[0]["ticket"], ticket);
    assert_eq!(level().await.unwrap(), DecimalValue::from_integer(2));

    // A client saw the first head just before another interruption. Even if
    // neither head survived, the first receipt must lead to the second intent.
    let next_ticket = next[0]["ticket"].as_str().unwrap();
    let second_path = receipts.join(nucleus::fact::sha256_hex(next_ticket.as_bytes()));
    let terminal = std::fs::read(&second_path).unwrap();
    let second_index = binding.join("sequence/2");
    let index_bytes = std::fs::read(&second_index).unwrap();
    ctx.store.save(&initial).unwrap();
    std::fs::remove_file(&second_path).unwrap();
    std::fs::remove_file(&second_index).unwrap();
    let outstanding = ctx.store.before_reservation(&id).unwrap();
    assert_eq!(outstanding.sequence, 2);
    assert_eq!(outstanding.pending.as_deref(), Some(next_ticket));
    assert_eq!(outstanding.progress.effects["0"], 1);
    assert_eq!(ctx.store.history(&outstanding, 0).unwrap()[1]["status"], "dispatching");
    let previous = std::fs::read(&first_index).unwrap();
    std::fs::remove_file(&first_index).unwrap();
    assert!(ctx.store.before_reservation(&id).unwrap_err().contains("Missing predecessor"));
    std::fs::write(&first_index, previous).unwrap();
    std::fs::write(&second_index, index_bytes).unwrap();
    std::fs::write(&second_path, std::fs::read(&receipt_path).unwrap()).unwrap();
    assert!(ctx.store.trace(&id, next_ticket).is_err());
    std::fs::write(&second_path, terminal).unwrap();
    assert_eq!(ctx.store.get(&id).unwrap().progress.effects["0"], 2);
    ctx.store.save(&checkpoint).unwrap();
    let mut head = ctx.store.before_reservation(&id).unwrap();
    assert!(head.pending.is_none());
    assert_eq!(head.sequence, 2);
    assert_eq!(head.progress.observation, 2);
    assert_eq!(head.progress.inference, 0);
    assert_eq!(head.progress.effects["0"], 2);
    let history = ctx.store.history(&head, 0).unwrap();
    assert_eq!(history.as_array().unwrap().len(), 2);
    for i in 0..2 {
        assert_eq!(history[i]["sequence"], i + 1);
        assert_eq!(history[i]["status"], "committed");
        assert_eq!(history[i]["dispositions"][0]["attempts"], 1);
        assert_eq!(history[i]["dispositions"][0]["receipt"], 0);
    }
    assert_eq!(history[1]["ticket"], next[0]["ticket"]);

    // The deadline elapsed while the intent was being made durable. No owner
    // was contacted, so refusal must retire the attempt without uncertainty.
    trace.sequence = 3;
    trace.ticket = "event:expired".into();
    trace.status = "prepared".into();
    trace.children[0].attempts.clear();
    trace.expires_at_ms = now() - 1;
    head.sequence = trace.sequence;
    head.pending = Some(trace.ticket.clone());
    let reason = ctx.begin_dispatch(&head, &mut trace, 0, true).await.unwrap_err();
    assert_eq!(reason, "Decision expired");
    assert_eq!(trace.status, "prepared");
    assert!(trace.children[0].attempts.is_empty());
    let mut changed = trace.clone();
    ctx.refuse(head, trace, reason).unwrap();
    let head = ctx.store.get(&id).unwrap();
    assert!(head.pending.is_none());
    assert_eq!(head.progress.effects["0"], 2);
    let refusal = ctx.store.history(&head, 2).unwrap();
    assert_eq!(refusal[0]["status"], "rejected");
    assert_eq!(refusal[0]["dispositions"][0]["attempts"], 0);
    assert_eq!(level().await.unwrap(), DecimalValue::from_integer(2));

    // The attachment still exists, but its capture guard no longer matches.
    changed.ticket = "event:changed".into();
    changed.sequence = 4;
    changed.expires_at_ms = now() + 10_000;
    changed.reads.insert("button".into(), json!({"events":["activated"],"instance":"old"}));
    let reason = ctx.begin_dispatch(&head, &mut changed, 0, true).await.unwrap_err();
    assert_eq!(reason, "The native event source changed before dispatch");
    assert!(changed.children[0].attempts.is_empty());
    assert_eq!(level().await.unwrap(), DecimalValue::from_integer(2));
    let mut dirs = vec![root.path().to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() { dirs.push(path); continue; }
            let bytes = std::fs::read(path).unwrap();
            assert!(!bytes.windows(marker.len()).any(|w| w == marker.as_bytes()));
        }
    }
}

#[tokio::test]
async fn recover_only_unapplied() {
    let root=tempfile::tempdir().unwrap();
    let engine=Arc::new(Engine::open_memory().await.unwrap());
    let host=prepare(&engine,"cell".into(),root.path().into()).unwrap();
    let ctx=host.context(&engine,None).unwrap();
    let owner=Arc::new(Hinge::default());
    owner.fail.store(true,Ordering::SeqCst);
    let _lease=engine.behaviors.attach("jig".into(),owner.clone()).unwrap();
    let mut graph=json!(Graph::direct());
    graph["retain"]=json!(true);
    graph["groups"]=json!([{"key":"independent","actions":[0,1],"atomic":false,
        "lifetime":"once","retry_unapplied":true}]);
    let id=enable(&ctx,json!({"name":"Interruption","runtime":{"graph":graph},"budget_ms":30000,
        "reads":{},"actions":[hinge("left"),hinge("right")]})).await;
    let ticket="first".to_owned();
    assert!(ctx.invoke(id.clone(),ticket.clone(),Value::Null,false,None).await.is_err());
    let before=ctx.store.trace(&id,&ticket).unwrap().unwrap();
    assert_eq!(before.status,"uncertain");
    assert_eq!(before.effects.len(),1);
    let after=ctx.redeliver(id.clone(),ticket.clone(),"Right hinge ledger has no entry".into()).await.unwrap();
    assert_eq!(after["status"],"committed");
    assert_eq!(after["children"][0]["attempts"].as_array().unwrap().len(),1);
    assert_eq!(after["children"][1]["attempts"].as_array().unwrap().len(),2);
    let list=owner.applied.lock().unwrap().clone();
    assert_eq!(list,vec![("left".into(),before.children[0].key.clone()),
        ("right".into(),before.children[1].key.clone())]);
    assert!(ctx.redeliver(id.clone(),ticket.clone(),"already done".into()).await.is_err());
    assert!(ctx.invoke(id,ticket,json!("conflict"),false,None).await.is_err());
}

mod privacy;

#[cfg(unix)]
#[tokio::test]
async fn isolated_provider_sessions() {
    use tokio::io::{AsyncReadExt,AsyncWriteExt};
    use tokio::net::{UnixListener,UnixStream};
    use tokio::time::{Duration,timeout};
    #[derive(Clone,Copy,Debug)]
    enum Reply { Healthy, Stale, WrongRevision, Repeat, WrongSession, Mixed, TooMany, Disconnected }
    use Reply::*;
    // Each row requires a fresh negotiation. Only complete valid results
    // permit a second request on the same connection.
    let rounds = [(Healthy,2), (Stale,2), (WrongRevision,1), (Repeat,1), (WrongSession,1),
        (Mixed,1), (TooMany,1), (Disconnected,1), (Healthy,2)];
    async fn receive(stream:&mut UnixStream)->Value {
        let n=stream.read_u32().await.unwrap();
        assert!(n<65536);
        let mut data=vec![0;n as usize];
        stream.read_exact(&mut data).await.unwrap();
        nucleus::geist::graph::decode(&data).unwrap()
    }
    async fn send(stream:&mut UnixStream,msg:Value) {
        let mut data=serde_json::to_vec(&msg).unwrap();
        stream.write_u32(data.len() as u32).await.unwrap();
        stream.write_all(&data).await.unwrap();
        data.fill(0);
    }
    let root=tempfile::tempdir().unwrap();
    let engine=Arc::new(Engine::open_memory().await.unwrap());
    let host=prepare(&engine,"cell".into(),root.path().into()).unwrap();
    let ctx=host.context(&engine,None).unwrap();
    let socket=root.path().join("worker");
    let listener=UnixListener::bind(&socket).unwrap();
    ctx.provider(None,"demo".into(),Some(socket.display().to_string())).await.unwrap();
    let server=tokio::spawn(async move {
        let mut previous=Value::Null;
        for (last,count) in rounds {
            let (mut stream,_)=listener.accept().await.unwrap();
            let mut hello=receive(&mut stream).await;
            assert_ne!(hello["session"],previous);
            previous=hello["session"].clone();
            assert_eq!(hello["requests"],1);
            assert_eq!(hello["cancel"],"disconnect");
            if matches!(last,WrongRevision) { hello["revision"]=json!("old"); }
            send(&mut stream,hello).await;
            for n in 0..count {
                if matches!(last,WrongRevision) { break; }
                let mut req=receive(&mut stream).await;
                assert_eq!(req["session"],previous);
                let progress=|ppm:u32| json!({"version":2,"session":req["session"],
                    "ticket":req["ticket"],"schema":req["schema"],"revision":req["revision"],
                    "progress_ppm":ppm});
                if n+1==count {
                    match last {
                        Repeat => {
                            send(&mut stream,progress(10)).await;
                            send(&mut stream,progress(10)).await;
                            break;
                        }
                        WrongSession => {
                            let mut stale=progress(100);
                            stale["session"]=json!("old");
                            send(&mut stream,stale).await;
                            break;
                        }
                        Mixed => {
                            let mut mixed=progress(1_000_000);
                            mixed["outputs"]=json!({"ready":true});
                            send(&mut stream,mixed).await;
                            break;
                        }
                        Disconnected => {
                            send(&mut stream,progress(1_000_000)).await;
                            stream.shutdown().await.unwrap();
                            break;
                        }
                        TooMany => {
                            for i in 1..=65 { send(&mut stream,progress(i)).await; }
                            break;
                        }
                        _ => {}
                    }
                }
                // The full progress allowance still permits a final result.
                for i in 1..=64 { send(&mut stream,progress(i * 15_625)).await; }
                req["outputs"]=json!({"ready":true});
                if n+1==count && matches!(last,Stale) { req["ticket"]=json!("another"); }
                send(&mut stream,req).await;
            }
            let mut byte=[0u8];
            assert_eq!(timeout(Duration::from_secs(10),stream.read(&mut byte))
                .await.unwrap().unwrap(),0,"Session not retired after {last:?}");
        }
    });
    let mut graph=json!(Graph::direct());
    graph["nodes"]["activation"]["processor"]=json!({"kind":"provider","revision":"one",
        "name":"demo","persistent":true,"read_only":true});
    let id=enable(&ctx,json!({"name":"Session","budget_ms":5000,"runtime":{"graph":graph},
        "reads":{},"result":{"read":"/model/ready"}})).await;
    for (round,(last,count)) in rounds.into_iter().enumerate() {
        for n in 0..count {
            let ticket=format!("test-{round}-{n}");
            let result=ctx.invoke(id.clone(),ticket.clone(),Value::Null,false,None).await;
            if n+1!=count || matches!(last,Healthy) {
                let t=result.unwrap();
                assert_eq!(t.decision.result,true);
                assert_eq!(t.usage.unwrap().calls,1);
                continue;
            }
            let reason=result.unwrap_err();
            let expected=match last {
                WrongRevision => reason.contains("did not negotiate"),
                Stale | WrongSession => reason.contains("Stale or incompatible"),
                Repeat | Mixed => reason.contains("Unexpected progress"),
                TooMany => reason.contains("progress message limit"),
                Disconnected => reason.to_lowercase().contains("eof") || reason.contains("end of file"),
                Healthy => unreachable!(),
            };
            assert!(expected,"{last:?}: {reason}");
            assert!(ctx.store.get(&id).unwrap().pending.is_none());
            // Repeating the failed ticket does not spend the returned credit.
            assert_eq!(ctx.invoke(id.clone(),ticket,Value::Null,false,None).await.unwrap_err(),
                "Private decision");
        }
        if round==0 {
            ctx.change(id.clone(),Change::Pause).await.unwrap();
            ctx.change(id.clone(),Change::Resume).await.unwrap();
        }
    }
    ctx.change(id,Change::Release).await.unwrap();
    timeout(Duration::from_secs(10),server).await.unwrap().unwrap();
}


#[tokio::test]
async fn switching_is_inert_and_requires_the_same_grant() {
    let root=tempfile::tempdir().unwrap();
    let engine=Arc::new(Engine::open_memory().await.unwrap());
    let host=prepare(&engine,"cell".into(),root.path().into()).unwrap();
    let ctx=host.context(&engine,None).unwrap();
    let _lease=engine.behaviors.attach("jig".into(),Arc::new(Hinge::default())).unwrap();
    let mut graph=json!(Graph::direct());
    graph["roles"]=json!({"axis":{"kind":"hinge","owner":"jig","maximum":1,
        "members":["left"],"actions":[0]}});
    let id=enable(&ctx,json!({"name":"Rebind","runtime":{"graph":graph},"budget_ms":30000,
        "reads":{},"actions":[hinge("left")]})).await;
    let old=ctx.store.get(&id).unwrap().draft;
    let Runtime::Graph(g)=&old.runtime else { unreachable!() };
    let next=g.role_revision("axis",vec!["right".into()],&old).unwrap();
    let plan=ctx.revision_plan(&id,&next).await.unwrap();
    let approval=plan["approval"].as_str().unwrap();
    let mut malformed=next.clone();
    malformed.actions[0].call.subject="unbound".into();
    assert!(ctx.publish_revision(malformed,Some(id.clone()),Some(approval)).await.is_err());
    assert_eq!(ctx.store.get(&id).unwrap().status,Status::Enabled);
    ctx.change(id.clone(),Change::Pause).await.unwrap();
    ctx.change(id.clone(),Change::Resume).await.unwrap();
    assert!(ctx.publish_revision(next.clone(),Some(id.clone()),Some(approval)).await.is_err());
    assert_eq!(ctx.store.get(&id).unwrap().status,Status::Enabled);
    let approved=ctx.revision_plan(&id,&next).await.unwrap();
    let result=ctx.publish_revision(next,Some(id.clone()),approved["approval"].as_str()).await.unwrap();
    let new:Revision=serde_json::from_value(result["binding"].clone()).unwrap();
    assert_eq!(new.revision,id.revision+1);
    assert!(ctx.store.get(&id).is_err());
    let head=ctx.store.get(&new).unwrap();
    assert_eq!(head.status,Status::Inert);
    assert!(head.grant.is_none());
    assert_eq!(head.draft.actions[0].call.subject,"right");
}


#[tokio::test]
async fn ack_order_does_not_change_action_memory_or_replay_a_success() {
    let root=tempfile::tempdir().unwrap();
    let engine=Arc::new(Engine::open_memory().await.unwrap());
    let host=prepare(&engine,"cell".into(),root.path().into()).unwrap();
    let ctx=host.context(&engine,None).unwrap();
    let owner=Arc::new(Hinge::default());
    owner.fail.store(true,Ordering::SeqCst);
    let _lease=engine.behaviors.attach("jig".into(),owner.clone()).unwrap();
    let mut graph=json!(Graph::direct());
    graph["retain"]=json!(true);
    graph["groups"]=json!([{"key":"two","actions":[0,1],"atomic":false,
        "lifetime":"once","retry_unapplied":true}]);
    graph["state"]=json!({"observed":{"domain":"boolean"},"worker":{"domain":"boolean","boundary":"inference"},
        "first":{"domain":"boolean","boundary":{"effect":{"action":0}}},
        "second":{"domain":"boolean","boundary":{"effect":{"action":1}}}});
    let id=enable(&ctx,json!({"name":"Contacts","runtime":{"graph":graph},"budget_ms":30000,
        "initial":{"observed":false,"worker":false,"first":false,"second":false},
        "memory":{"observed":{"literal":true},"worker":{"literal":true},
            "first":{"literal":true},"second":{"literal":true}},
        "reads":{},"actions":[hinge("right"),hinge("left")]})).await;
    let ticket="two".to_owned();
    assert!(ctx.invoke(id.clone(),ticket.clone(),Value::Null,false,None).await.is_err());
    let pending=ctx.store.get(&id).unwrap();
    assert_eq!(pending.memory["observed"],true);
    assert_eq!(pending.memory["worker"],false);
    assert_eq!(pending.memory["first"],false);
    assert_eq!(pending.memory["second"],true);
    let t=ctx.store.trace(&id,&ticket).unwrap().unwrap();
    assert_eq!(t.unresolved(),Some(0));
    assert_eq!(t.children[1].receipt,Some(0));
    let reply=ctx.redeliver(id.clone(),ticket,"Owner confirms first contact had no effect".into()).await.unwrap();
    assert_eq!(reply["children"][0]["receipt"],1);
    assert_eq!(reply["children"][1]["receipt"],0);
    assert_eq!(reply["status"],"committed");
    let after=ctx.store.get(&id).unwrap();
    assert_eq!(after.memory["first"],true);
    assert_eq!(after.progress.inference,0);
    assert_eq!(after.progress.observation,1);
    assert_eq!(after.progress.effects["0"],1);
    assert_eq!(after.progress.effects["1"],1);
    assert_eq!(owner.applied.lock().unwrap().len(),2);
}

#[tokio::test]
async fn one_native_occurrence_visits_each_current_binding_once() {
    let root=tempfile::tempdir().unwrap();
    let engine=Arc::new(Engine::open_memory().await.unwrap());
    let host=prepare(&engine,"cell".into(),root.path().into()).unwrap();
    let ctx=host.context(&engine,None).unwrap();
    let owner=Arc::new(Hinge::default());
    let lease=engine.behaviors.attach("jig".into(),owner.clone()).unwrap();
    let emit=lease.emitter();
    let source=json!({"owner":"jig","member":"event","subject":"button","version":1,"part":["go"]});
    let mut graph=json!(Graph::direct());
    graph["trigger"]=json!({"source":"button","event":"activated","max_age_ms":10000});
    let mut ids=vec![];
    for i in 0..9 {
        let name=format!("hinge-{i}");
        ids.push(enable(&ctx,json!({"name":name,"runtime":{"graph":graph},"budget_ms":10000,
            "reads":{"button":source},"actions":[hinge(&name)]})).await);
    }
    let one=ids.remove(3);
    let capture=||emit.capture(serde_json::from_value(source.clone()).unwrap(),guard(),"activated",json!({})).unwrap();
    let delayed=capture();
    ctx.change(one.clone(),Change::Pause).await.unwrap();
    let first=emit.deliver(&engine,capture()).await.unwrap();
    ids.sort_by(|a,b|a.uid.cmp(&b.uid));
    assert_eq!(first.as_array().unwrap().len(),ids.len());
    for (i,id) in ids.iter().enumerate() {
        assert_eq!(first[i]["binding"],json!(id));
        assert_eq!(first[i]["status"],"committed");
        ctx.change(id.clone(),Change::Release).await.unwrap();
    }
    assert!(!emit.listens(&engine,"button"));
    ctx.change(one.clone(),Change::Resume).await.unwrap();
    assert_eq!(emit.deliver(&engine,delayed).await.unwrap(),json!([]));
    let next=emit.deliver(&engine,capture()).await.unwrap();
    assert_eq!(next.as_array().unwrap().len(),1);
    assert_eq!(next[0]["binding"],json!(one));
    assert_eq!(owner.applied.lock().unwrap().len(),9);
}

