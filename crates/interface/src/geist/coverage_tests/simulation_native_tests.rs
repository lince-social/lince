//! Carry each reviewed Castle command through the real adapter on a synthetic
//! Cell. Replies return to the same mounted Castle before its next operation.
use super::*;
use crate::adapter::{runs::{self, Heard, Runs}, spaces::SimulationFixture};
use lince_content::{bus::{Body, Envelope, Receipt, Request as Bus}, vocab::Lod};
use lince_scene::{Content, Text};
use lince_spaces::simulation::{Answer, Command, Draft, Operation, PREFIX};
use std::{path::Path, time::Instant};

const ITEM: ItemId = 41;
const OPS: &str = "simulation-native";
const CMDS: &str = "simulation-command";

struct Panel {
    stage: StageDouble,
    subject: String,
}

struct Queued {
    id: u64,
    spec: Arc<str>,
    family: &'static str,
    name: String,
}

impl Queued {
    fn record(&self, cases: &mut Cases, evidence: Value) {
        let digest = nucleus::json::sha256_hex(&(self.id, self.spec.as_ref(), evidence)).unwrap();
        cases.save(self.family, &self.name, json!({
            "kind":"mounted Simulation Castle with private adapter",
            "receipt":digest, "review":true, "queued":true, "adapter":true,
            "refusal":"Different native command and stale review left the queue empty"
        }));
    }
}

impl Panel {
    fn mount(directory: &Path, draft: &Draft) -> Self {
        use crate::adding::{NewItem, new_placement};
        let (content, block) = headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
        let mut stage = StageDouble::new(content, block, [1280., 2200.]);
        let w = stage.w();
        install_store(w, directory);
        let kind = crate::spaces::components::SIMULATION;
        let item = NewItem {
            placement: new_placement(Content::Native {kind:Text::from(kind)},
                [0.,0.],[1200.,2000.],"Simulation Castle"),
            area: None,
            settings: vec![("simulation.castle".into(),
                lince_scene::Value::Text(serde_json::to_string(draft).unwrap().into()))],
        };
        let subject = item.placement.pid.ulid();
        store::declare_in(w, ITEM, &item, Some(0));
        stage.place(ITEM, [0.,0.], [1200.,2000.], Lod::Live);
        stage.attach();
        stage.pump();
        assert!(simulation::discover(stage.w(), ITEM).is_some());
        assert!(!stage.w().store.out.iter().any(|r| matches!(r, Bus::Run { .. })));
        Self { stage, subject }
    }

    fn queue(&mut self, family: &'static str, name: &str, args: Value) -> Queued {
        let call = Call { subject: self.subject.clone(), ..desktop(&format!("{family}/{name}"), args) };
        let w = self.stage.w();
        let mut invalid = call.clone();
        invalid.args = if name == "Observe" {
            json!({"command":{"Observe":{"records":[]}}})
        } else {
            json!({"command":{"Control":{"id":0,"operation":"Stop","through":"0"}}})
        };
        assert!(handle(w, Intent::Check(invalid), false).is_err());
        let offer = handle(w, Intent::Check(call.clone()), false)
            .unwrap_or_else(|e| panic!("{} review: {e}",call.member));
        assert_eq!(offer["review"], true);
        assert!(handle(w, apply(&call, json!("changed")), false).is_err());
        assert!(!w.store.out.iter().any(|r| matches!(r, Bus::Run { .. })));
        let reply = handle(w, apply(&call, offer["guard"].clone()), false).unwrap();
        assert!(handle(w, apply(&call, offer["guard"].clone()), false).is_err());
        let mut queued = w.store.out.drain(..).filter_map(|row| match row {
            Bus::Run { id, spec, .. } => Some((id, spec)), _ => None,
        });
        let (id, spec) = queued.next().expect("Missing native Simulation command");
        assert!(queued.next().is_none());
        let command: Value = serde_json::from_str(spec.strip_prefix(PREFIX).unwrap()).unwrap();
        assert_eq!(reply["outcome"]["id"], id);
        assert_eq!(reply["outcome"]["queued"], true);
        assert_eq!(reply["outcome"]["subject"], self.subject);
        if family == CMDS {
            assert!(command.get(name).is_some());
            assert_eq!(command, call.args["command"]);
        } else {
            assert_eq!(reply["outcome"]["operation"], name);
            let kind = reply["outcome"]["command"].as_str().unwrap();
            assert_eq!(command[kind]["operation"], name);
        }
        Queued { id, spec, family, name:name.into() }
    }

    fn operation(&mut self, op: Operation) -> Queued {
        self.queue(OPS, json!(op).as_str().unwrap(), Value::Null)
    }

    fn answer(&mut self, cases: &mut Cases, sent: Queued, result: runs::Outcome) -> Arc<Answer> {
        let message = result.unwrap_or_else(|e| panic!("{} adapter: {e}", sent.name)).unwrap();
        let answer = message.get::<Arc<Answer>>().unwrap().clone();
        let id = sent.id;
        self.stage.w().apply_envelope(&Envelope { stamp:0, body:Body::Receipt(
            Receipt::Done { id, result:Ok(Some(message)) }
        )});
        self.stage.pump();
        assert!(self.stage.w().run_state(id).is_none());
        sent.record(cases, json!([answer.status, answer.steps, answer.result, answer.evidence]));
        answer
    }

    async fn finish(&mut self, fixture: &SimulationFixture, cases: &mut Cases, sent: Queued) -> Arc<Answer> {
        let result = runs::finish_for_test(sent.id, fixture.work(sent.id, &sent.spec)).await;
        self.answer(cases, sent, result)
    }

    async fn run(&mut self, fixture: &SimulationFixture, cases: &mut Cases, op: Operation) -> Arc<Answer> {
        let sent = self.operation(op);
        self.finish(fixture, cases, sent).await
    }
}

fn daily() -> Draft {
    Draft { scenario: serde_json::to_string_pretty(&::simulation::fixtures::daily()).unwrap(), ..Draft::default() }
}

async fn progress(runs: &mut Runs, heard: &mut Heard, id: u64, paused: bool) -> crate::bus::Progress {
    tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            let mut messages = runs.flush(Instant::now());
            if messages.is_empty() {
                tokio::select! {
                    Some((_, end)) = heard.ends.recv() => panic!("Run ended before progress: {end:?}"),
                    Some(key) = heard.wakes.recv() => {
                        if let Some(msg) = runs.woke(key, Instant::now()) { messages.push((key, msg)); }
                    }
                    _ = tokio::time::sleep(runs::PROGRESS_EVERY) => {}
                }
            }
            for (key, msg) in messages {
                assert_eq!(key, id);
                if !paused || msg.partial.as_ref().and_then(|r| r.get::<Arc<Answer>>())
                    .is_some_and(|a| a.paused && a.single_steps > 0)
                {
                    return msg;
                }
            }
        }
    }).await.expect("Missing native Simulation progress")
}

async fn controls(dir: &Path, fixture: &SimulationFixture, cases: &mut Cases) {
    let draft = daily();
    let mut panel = Panel::mount(dir, &draft);
    let start = Command::Start { draft: draft.clone(), operation: Operation::Validate };
    let sent = panel.queue(CMDS, "Start", json!({"command":start}));
    assert_eq!(panel.finish(fixture, cases, sent).await.status, "Setup valid");
    let step = panel.operation(Operation::Step);
    let (mut runs, mut heard) = Runs::new();
    runs.start(step.id, false, fixture.work(step.id, &step.spec));
    let current = progress(&mut runs, &mut heard, step.id, true).await;
    assert!(current.note.as_deref().is_some_and(|note| note.contains("Paused")));
    let control = Command::Control { id: step.id, operation: Operation::Pause, through: draft.through };
    let sent = panel.queue(CMDS, "Control", json!({"command":control}));
    panel.finish(fixture, cases, sent).await;
    for op in [Operation::Pause, Operation::Through, Operation::Stop] {
        panel.run(fixture, cases, op).await;
    }
    let (id, result) = heard.ends.recv().await.unwrap();
    assert_eq!(id, step.id);
    let answer = panel.answer(cases, step, runs.ended(id, result).unwrap().1);
    assert!(answer.stopped && answer.single_steps > 0);
}

async fn records(dir: &Path, engine: &engine::Engine, fixture: &SimulationFixture, cases: &mut Cases) {
    use ::simulation::proposal::{Change, Edit};
    let uid = engine.act(engine::actions::Action::CreateRecord {
        slug: None, kind: nucleus::RecordKind::Plain, head: "Study".into(),
        body: "Only in this temporary Cell".into(), quantity: 1.0,
    }, None).await.unwrap().created.unwrap();
    let draft = Draft { record:uid.clone(), current_database:true, selected_cell:"current".into(),
        scenario:serde_json::to_string_pretty(&::simulation::fixtures::current_database(
            nucleus::execution::now().timestamp_millis())).unwrap(), ..Draft::default() };
    let mut panel = Panel::mount(dir, &draft);
    let capture = panel.run(fixture, cases, Operation::Capture).await;
    assert!(capture.scenario.is_some() && capture.sources.is_some());
    let fresh = panel.run(fixture, cases, Operation::Recapture).await;
    let mut scenario: ::simulation::scenario::Scenario =
        serde_json::from_str(fresh.scenario.as_ref().unwrap()).unwrap();
    let proposal = scenario.proposal.as_mut().unwrap();
    let record = &proposal.records[0];
    assert_eq!(record.uid, uid);
    let observe = Command::Observe { records:vec![(uid.clone(), record.revision)] };
    let sent = panel.queue(CMDS, "Observe", json!({"command":observe}));
    let (mut runs, mut heard) = Runs::new();
    runs.start(sent.id, false, fixture.work(sent.id, &sent.spec));
    let current = progress(&mut runs, &mut heard, sent.id, false).await;
    assert!(current.note.as_deref().unwrap().contains("match the current Cell"));
    let owner = |revision| Intent::Release(Revision { uid:"mounted".into(), revision });
    let w = panel.stage.w();
    assert_eq!(handle(w, owner(2), false).unwrap()["released_simulation"], 0);
    assert_eq!(handle(w, owner(1), false).unwrap()["released_simulation"], 1);
    assert!(w.store.out.iter().any(|r| matches!(r, Bus::Stop {id} if *id == sent.id)));
    assert!(runs.stop(sent.id).is_some());
    sent.record(cases, json!([current.note.as_deref(), "released"]));
    proposal.changes.push(Change {
        id:"revise".into(), record:uid.clone(), after_ms:0,
        edit:Edit::Text { head:Some("Private revision".into()), body:None },
    });
    let revised = Draft { current_database:false, source:fresh.sources.clone().unwrap(),
        scenario:serde_json::to_string_pretty(&scenario).unwrap(), ..draft };
    let mut comparison = Panel::mount(dir, &revised);
    let result = comparison.run(fixture, cases, Operation::Compare).await;
    assert!(result.selected_run.is_some() && result.evidence.contains("baseline_run"));
    let second = comparison.run(fixture, cases, Operation::InspectOther).await;
    assert!(second.result.is_some());
    assert_eq!(::store::records::get(&engine.store.pool, &uid).await.unwrap().unwrap().head, "Study");
}

pub(super) async fn exercise(cases: &mut Cases) {
    let description = workspace::describe(None, false).unwrap();
    assert_eq!(description[OPS].as_array().unwrap().len(), 21);
    assert_eq!(description[CMDS].as_array().unwrap().len(), 3);
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    let engine = Arc::new(engine::Engine::open_memory().await.unwrap());
    let fixture = SimulationFixture::new(dir.to_path_buf(), cell::CellRuntime {
        speech:None, commands:Default::default(), engine:engine.clone(), store:engine.store.clone(),
        lanes:Default::default(), wire:Default::default(), information:None, fiote:None,
    });
    let mut panel = Panel::mount(dir, &daily());
    assert_eq!(panel.run(&fixture, cases, Operation::Validate).await.status, "Setup valid");
    let saved = panel.run(&fixture, cases, Operation::SaveChecks).await;
    assert_eq!(saved.saved_set.as_ref().unwrap()["revision"], 1);
    assert!(panel.run(&fixture, cases, Operation::ListChecks).await.evidence.contains("My checks"));
    let loaded = panel.run(&fixture, cases, Operation::LoadChecks).await;
    assert_eq!(loaded.saved_set, saved.saved_set);
    let mut failing = ::simulation::fixtures::daily();
    let nucleus::simulation::Predicate::QuantityEquals { expected, .. } = &mut failing.checks[0].predicate
        else { panic!("Missing daily quantity check"); };
    expected.value = ::store::exact::integer(99);
    let mut fail = Panel::mount(dir, &Draft {
        scenario:serde_json::to_string_pretty(&failing).unwrap(), ..Draft::default()
    });
    let run = fail.run(&fixture, cases, Operation::Run).await;
    assert!(run.result.is_some() && run.selected_run.is_some());
    let inspect = fail.run(&fixture, cases, Operation::Inspect).await;
    assert_eq!(run.result, inspect.result);
    let replay = fail.run(&fixture, cases, Operation::Replay).await;
    assert!(replay.status.starts_with("Replay:"));
    let reduced = fail.run(&fixture, cases, Operation::Reduce).await;
    assert!(reduced.status.contains("Reproduction verified: true"));
    let saved = panel.run(&fixture, cases, Operation::SaveCase).await;
    assert_eq!(saved.status, "Case saved");
    let finished = panel.run(&fixture, cases, Operation::Cases).await;
    assert!(finished.status.contains("1 cases finished, 1 passed"));
    let seeds = dir.join("simulations/seeds");
    std::fs::write(seeds.join("sample.lingua"), "Inventory (@stock: 10) {}\n").unwrap();
    let lingua = panel.run(&fixture, cases, Operation::Lingua).await;
    assert!(lingua.scenario.as_deref().unwrap().contains("sample.lingua"));
    let mut selected = ::simulation::fixtures::daily();
    selected.checks.retain(|check| check.id == "fact-chain");
    let mut search = Panel::mount(dir, &Draft {
        scenario:serde_json::to_string_pretty(&selected).unwrap(), ..Draft::default()
    });
    for op in [Operation::Search, Operation::SearchSelected] {
        let answer = search.run(&fixture, cases, op).await;
        let summary: Value = serde_json::from_str(&answer.evidence).unwrap();
        assert!(summary["cursor"]["next_case"].as_u64().unwrap() >= 1);
    }
    Box::pin(controls(dir, &fixture, cases)).await;
    Box::pin(records(dir, &engine, &fixture, cases)).await;
    assert_eq!(cases.receipts.len(), 24);
}

#[tokio::test]
async fn mounted_simulation_commands_and_operations_reach_the_private_adapter() {
    Box::pin(exercise(&mut Cases::default())).await;
}
