use engine::Engine;
use fiote::{communication::decision::Candidate, tools::Registry};
use lince_laboratory::geist::{
    goals::{Edit, Experiment},
    worker::{Capture, Evidence, Subject},
};
use nucleus::json::sha256_hex;
use serde_json::{Value, json};
use std::sync::Arc;

pub async fn operator(engine: &Engine, command: Value) -> Value {
    engine.geist(None, serde_json::from_value(command).unwrap()).await.unwrap()
}

pub fn session(engine: &Arc<Engine>, thread: &str) -> (transport::native::NativeTools, Registry) {
    let connection = transport::Session::local(
        engine.clone(),
        Arc::new(transport::LaneHub::new()),
        nucleus::new_uid("fiote"),
    ).into_native_tools(transport::native::Context {
        agent: "assistant".into(),
        record: "assistant".into(),
        thread: thread.into(),
    });
    let mut tools = Registry::default();
    connection.register(&mut tools);
    (connection, tools)
}

pub async fn tool(tools: &Registry, command: Value) -> Value {
    tools.run("lince_geist", json!({"request":command.to_string()})).await
}

/// Follow opaque cursors on the original conversation. This must never
/// restart an experiment to obtain the remainder of its receipt.
pub async fn read(tools: &Registry, mut response: Value) -> Value {
    assert_eq!(response["ok"], true, "{}", response["error"]);
    if response["result"].get("json_chunk").is_none() {
        return response["result"].take();
    }
    let total = response["result"]["total"].as_u64().unwrap() as usize;
    assert!(total <= 16 << 20);
    let mut data = String::with_capacity(total);
    loop {
        let page = &response["result"];
        assert_eq!(page["total"], total);
        assert_eq!(page["offset"], data.len());
        let chunk = page["json_chunk"].as_str().unwrap();
        assert!(!chunk.is_empty() && data.len() + chunk.len() <= total);
        data.push_str(chunk);
        if page["next"].is_null() {
            break;
        }
        assert!(page["next"]["cursor"].is_string());
        response = tool(tools, page["next"].clone()).await;
        assert_eq!(response["ok"], true, "{}", response["error"]);
    }
    assert_eq!(data.len(), total);
    serde_json::from_str(&data).unwrap()
}

pub struct Offer {
    pub description: Candidate,
    pub binding: Value,
    task: Experiment,
}

impl Offer {
    pub async fn new(engine: &Engine, subject: Subject, title: &str, purpose: &str) -> Self {
        // Start in the same incomplete editor for both clients. The granted
        // skill carries typed fields, a one-trial ceiling and no remote calls.
        let source = subject.draft();
        let mut draft = source.clone();
        draft.outcome = None;
        draft.methods.clear();
        draft.products.clear();
        assert!(subject.resolve(draft.clone()).is_err());
        let mut budget = source.budget;
        budget.trials = 1;
        assert_eq!(budget.remote_calls, 0);
        let edits = [
            Edit::Goal(source.outcome.unwrap()),
            Edit::SearchWith(source.methods),
            Edit::Deliver(source.products),
            Edit::Limit(budget),
        ];
        let mut manual = draft.clone();
        for edit in &edits {
            manual.edit(edit.clone());
        }
        let task = subject.resolve(manual).unwrap();
        let typed = draft.from_fiote(&serde_json::to_vec(&edits).unwrap()).unwrap();
        let proposed = subject.resolve(typed.clone()).unwrap();
        assert_eq!(json!(proposed), json!(task));
        assert_eq!(proposed.id().unwrap(), task.id().unwrap());

        let saved = operator(engine, json!({"do":"install","draft":{
            "name":title,"runtime":"rule","reads":{},"budget_ms":30000,
            "fiotes":["concierge"],"actions":[{"call":{
                "owner":"laboratory","member":"model","version":1,
                "args":{"subject":subject,"draft":typed}
            }}]
        }})).await;
        let binding = saved["binding"].clone();
        operator(engine, json!({"do":"change","binding":binding,"change":"enable"})).await;
        Self {
            description: Candidate {record:nucleus::new_uid("r"), title:title.into(), purpose:purpose.into()},
            binding,
            task,
        }
    }

    pub fn invoke(&self, ticket: &str) -> Value {
        json!({"do":"invoke","binding":self.binding,"ticket":ticket})
    }

    pub async fn direct(&self, engine: &Engine) -> Value {
        let receipt = operator(engine, self.invoke("direct")).await;
        self.proof(&receipt)
    }

    pub fn proof(&self, receipt: &Value) -> Value {
        assert_eq!(receipt["binding"], self.binding);
        assert_eq!(receipt["status"], "committed");
        assert_eq!(receipt["effects"].as_array().unwrap().len(), 1);
        let effect = &receipt["effects"][0];
        let capture: Capture = serde_json::from_value(effect["capture"].clone()).unwrap();
        assert_eq!(effect["experiment"], sha256_hex(&capture).unwrap());
        assert_ne!(capture.enforcement, "not started");
        let report = &capture.report;
        assert_eq!(report.ticket, capture.input.ticket);
        assert_eq!(report.ticket.task, self.task.id().unwrap());
        assert_eq!(report.source, self.task.offer().base);
        assert_eq!(json!(capture.input.draft), json!(self.task.draft()));
        assert!(report.feasible && report.steps > 0);
        assert!(capture.replay().unwrap());
        let observed = match &report.evidence {
            Evidence::Room(room) => {
                assert!(room.replay_equal && room.checkpoint_equal);
                assert_eq!(room.ordinary.visit.impulses, 0);
                let visit = &room.actual.visit;
                assert_eq!(visit.impulses, 1);
                assert_eq!(visit.override_edges.len(), 8);
                json!({"impulses":visit.impulses,"flashes":visit.override_edges.len()/2})
            }
            Evidence::Site(site) => {
                assert!(!site.alternatives.is_empty() && !site.frontier.is_empty());
                json!({"designs":site.alternatives.len(),"expanded":site.expanded,
                    "frontier":site.frontier,"context":sha256_hex(&site.context).unwrap()})
            }
            _ => panic!("Unexpected experiment"),
        };
        json!({
            "name":self.description.title,"binding":self.binding,
            "task":report.ticket.task,"source":report.source,
            "budget":self.task.draft().budget,
            "methods":self.task.draft().methods,"products":self.task.draft().products,
            "grants":sha256_hex(&self.task.offer().actions).unwrap(),
            "observations":self.task.offer().observations,"evaluator":self.task.offer().evaluator,
            "decision":sha256_hex(&receipt["decision"]).unwrap(),
            "report":sha256_hex(report).unwrap(),"observed":observed,
            "steps":report.steps,"material_g":report.material_g
        })
    }
}
