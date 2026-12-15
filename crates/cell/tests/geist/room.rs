//! The same saved experiment, once by a local operator and once through the
//! native Fiote tool. The caller selects a binding and cannot supply a policy.
use super::*;
use engine::geist::{Intent, Owner};
use lince_laboratory::geist::{
    digest,
    goals::{Method, Product, Session},
    runtime::Will,
    worker::{self, Evidence, InputData, Subject},
};
use nucleus::geist::Call;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Room {
    saved: Call,
    runs: AtomicUsize,
}

#[async_trait::async_trait]
impl Owner for Room {
    async fn handle(&self, _: Option<&str>, intent: Intent) -> Result<Value, String> {
        match intent {
            Intent::Describe(_) => Ok(json!({"version":1,"members":["run"]})),
            Intent::Discover(_) => Ok(json!({"subjects":["hall"]})),
            Intent::Check(call) if call == self.saved => {
                Ok(json!({"guard":call.args["ticket"]["task"],"review":false}))
            }
            Intent::Apply { call, guard, .. }
                if call == self.saved && guard == call.args["ticket"]["task"] =>
            {
                let input: InputData = serde_json::from_value(call.args).unwrap();
                let task = input.subject.resolve(input.draft.clone())?;
                let source = task.offer().base;
                let cost = input.subject.cost(&task)?;
                let mut session = Session::new(task)?;
                let ticket = session.reserve(Method::Direct, Product::Binding, cost)?;
                assert_eq!(ticket, input.ticket);
                assert_eq!(guard, json!(ticket.task));
                self.runs.fetch_add(1, Ordering::Relaxed);
                // Evaluate the sealed bytes with the Laboratory worker codec.
                // Hash the complete evidence instead of returning a large trace
                // through a conversation.
                let bytes = serde_json::to_vec(&input).unwrap();
                let answer = worker::evaluate(&bytes, &digest(&bytes))?;
                let report = worker::decode(&answer, ticket, source)?;
                session.settle(report.ticket, None)?;
                let Evidence::Room(room) = &report.evidence else {
                    panic!("Expected a room comparison")
                };
                assert!(report.feasible && room.replay_equal && room.checkpoint_equal);
                assert_eq!(room.ordinary.visit.impulses, 0);
                let visit = &room.actual.visit;
                Ok(json!({"task":ticket.task,"source":source,
                    "evidence":digest(&serde_json::to_vec(&report.evidence).unwrap()),
                    "impulses":visit.impulses,"edges":visit.override_edges.len()}))
            }
            Intent::Release(_) => Ok(Value::Null),
            _ => Err("Select the saved hall experiment".into()),
        }
    }
}

#[tokio::test]
async fn local_and_scoped_fiote_run_the_same_saved_welcome_task_and_revision() {
    let (engine, _root) = host().await;
    let subject = Subject::room(Will::Welcome);
    let draft = subject.draft();
    let task = subject.resolve(draft.clone()).unwrap();
    let cost = subject.cost(&task).unwrap();
    let ticket = Session::new(task)
        .unwrap()
        .reserve(Method::Direct, Product::Binding, cost)
        .unwrap();
    let room = Arc::new(Room {
        saved: Call {
            owner: "room".into(),
            member: "run".into(),
            subject: "hall".into(),
            version: 1,
            part: vec![],
            args: json!(InputData {
                subject,
                draft,
                ticket
            }),
        },
        runs: AtomicUsize::new(0),
    });
    let _lease = engine
        .behaviors
        .attach("room".into(), room.clone())
        .unwrap();
    let binding = enable(
        &engine,
        json!({
            "name":"Welcome visitors","budget_ms":30000,"fiotes":["concierge"],
            "runtime":"rule","reads":{},"actions":[{"call":room.saved}]
        }),
    )
    .await;
    let invoke = |key: &str| json!({"do":"invoke","binding":binding,"ticket":key});
    let direct = request(&engine, invoke("local")).await.unwrap();
    assert_eq!(direct["status"], "committed");
    assert_eq!(direct["binding"], binding);
    assert_eq!(direct["effects"][0]["task"], json!(ticket.task));
    assert_eq!(direct["effects"][0]["impulses"], 1);
    assert_eq!(direct["effects"][0]["edges"], 8);

    let (_other, denied) = conversation(&engine, "stranger");
    let (_connection, helper) = conversation(&engine, "concierge");
    assert_eq!(tool(&denied, invoke("scoped")).await["ok"], false);
    assert_eq!(room.runs.load(Ordering::Relaxed), 1);
    let reply = tool(&helper, invoke("scoped")).await;
    let scoped = &reply["result"];
    assert_eq!(scoped["status"], "committed", "{reply}");
    assert_eq!(scoped["binding"], binding);
    assert_eq!(scoped["decision"], direct["decision"]);
    assert_eq!(scoped["effects"], direct["effects"]);
    assert_eq!(tool(&helper, invoke("scoped")).await, reply);
    assert_eq!(room.runs.load(Ordering::Relaxed), 2);

    // Go through the provider, the normal Fiote turn and its tool-result
    // message. The provider chooses a behavior, never the scene or its grants.
    let scripted = fiote_turn::invoke(&helper, invoke("turn")).await;
    assert_eq!(scripted["binding"], binding);
    assert_eq!(scripted["decision"], direct["decision"]);
    assert_eq!(scripted["effects"], direct["effects"]);
    assert_eq!(room.runs.load(Ordering::Relaxed), 3);
    assert_eq!(fiote_turn::invoke(&helper, invoke("turn")).await, scripted);
    assert_eq!(room.runs.load(Ordering::Relaxed), 3);
}
