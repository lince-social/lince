//! Compare real bench connectivity and a pinned local catalogue against
//! worker candidates, including invalid requests at every command boundary.
use super::{Engine, Receipts, json, pair, record, run};
// The Lince parts sample is regression input, not shipped: lince-ecad's tests build it.
#[path = "../../../ecad/tests/support/parts.rs"]
mod fixture;
use lince_ecad::{
    Board, Design, Document, Instance, Module, Pin, Role,
    catalogue::{Catalogue, Fork, Key, LocalEdit},
    prototype::{Prototype, demo_document},
};
use std::collections::BTreeMap;

pub(super) async fn exercise(engine: &Engine, out: &mut Receipts) {
    bench(engine, out).await;
    catalogue(engine, out).await;
}

async fn bench(engine: &Engine, out: &mut Receipts) {
    let doc = demo_document().unwrap();
    let mut request = json!({"operation":"prototype","source":doc,"revision":doc.revision(),
        "prototype_id":7,"prototype_revision":1});
    for (command, bad, reason) in [
        (json!({"Seat":{"instance":1,"pose":{"anchor_terminal":11,"anchor_hole":"bb.E1","quarter_turns":0}}}),
         json!({"Seat":{"instance":1,"pose":{"anchor_terminal":91,"anchor_hole":"bb.E1","quarter_turns":0}}}),
         "unknown lead"),
        (json!({"Provisional":{"instance":2,"pose":{"anchor_terminal":11,"anchor_hole":"socket.1","quarter_turns":0}}}),
         json!({"Provisional":{"instance":1,"pose":{"anchor_terminal":11,"anchor_hole":"socket.1","quarter_turns":0}}}),
         "cannot stage an already seated part"),
        (json!({"Cancel":{"instance":2}}), json!({"Cancel":{"instance":1}}),
         "cannot cancel an accepted placement"),
        (json!({"Rail":{"group":"bb.plus.upper","split_at":"bb.plus2"}}),
         json!({"Rail":{"group":"bb.plus.upper","split_at":"bb.minus2"}}),
         "split belongs to the other rail"),
        (json!({"Attach":{"id":20,"wire":{"ends":["bb.A1","socket.post1"],"bends":[],"rgb":[0,0,255]}}}),
         json!({"Attach":{"id":20,"wire":{"ends":["bb.E1","socket.post1"],"bends":[],"rgb":[0,0,255]}}}),
         "occupied lead hole"),
        (json!({"Reconnect":{"id":20,"tip":"Start","hole":"bb.A3"}}),
         json!({"Reconnect":{"id":20,"tip":"Start","hole":"missing"}}),
         "unknown terminal hole"),
        (json!({"Reshape":{"id":20,"bends":[[7620000,20320000]],"rgb":[0,255,0]}}),
         json!({"Reshape":{"id":20,"bends":[[1000000001,0]],"rgb":[0,255,0]}}),
         "bend outside the coordinate domain"),
        (json!({"Detach":{"id":20}}), json!({"Detach":{"id":21}}), "unknown jumper"),
        (json!({"Solder":{"ends":["perf.A1","perf.B1"],"connected":true}}),
         json!({"Solder":{"ends":["perf.A1","perf.C2"],"connected":true}}),
         "nonadjacent bridge"),
        (json!({"Unseat":{"instance":1}}), json!({"Unseat":{"instance":2}}), "absent component"),
    ] {
        let member = command.as_object().unwrap().keys().next().unwrap().clone();
        request["command"] = command;
        let mut refused = request.clone();
        refused["command"] = bad;
        let result = pair(engine, &request, &refused, reason).await;
        let bench = Prototype::reopen(&doc, &serde_json::to_vec(&result["prototype"]).unwrap()).unwrap();
        let topology = bench.topology(&doc).unwrap();
        assert_eq!(topology.revision, request["prototype_revision"].as_u64().unwrap() + 1);
        assert_eq!(result["prototype_revision"], topology.revision);
        assert_eq!(result["hole_net"], json!(topology.hole_net));
        assert_ne!(result["previous_prototype_digest"], result["prototype_digest"]);
        match member.as_str() {
            "Seat" => {
                assert_eq!(topology.pin_hole[&Pin { instance: 1, terminal: 11 }], "bb.E1");
                assert_eq!(result["changes"].as_array().unwrap().len(), 4);
            }
            "Provisional" | "Cancel" => {
                if member == "Provisional" {
                    assert_eq!(bench.provisional()[&2].anchor_hole, "socket.1");
                } else {
                    assert!(bench.provisional().is_empty());
                }
                assert_eq!(result["changes"], json!([]));
                assert!(topology.pin_hole.keys().all(|p| p.instance == 1));
                assert_eq!(topology.pin_hole[&Pin { instance: 1, terminal: 11 }], "bb.E1");
            }
            "Rail" => {
                assert_eq!(bench.rails()["bb.plus.upper"].as_deref(), Some("bb.plus2"));
                assert_ne!(topology.hole_net["bb.plus1"], topology.hole_net["bb.plus2"]);
                assert_eq!(topology.hole_net["bb.minus1"], topology.hole_net["bb.minus2"]);
            }
            "Attach" => assert_eq!(topology.hole_net["bb.E1"], topology.hole_net["socket.post1"]),
            "Reconnect" => {
                assert_ne!(topology.hole_net["bb.E1"], topology.hole_net["socket.post1"]);
                assert_eq!(topology.hole_net["bb.E3"], topology.hole_net["socket.post1"]);
            }
            "Reshape" => {
                assert_eq!(bench.jumpers()[&20].bends, [[7620000, 20320000]]);
                assert_eq!(bench.jumpers()[&20].rgb, [0, 255, 0]);
                assert_eq!(topology.hole_net["bb.E3"], topology.hole_net["socket.post1"]);
            }
            "Detach" => assert_ne!(topology.hole_net["bb.E3"], topology.hole_net["socket.post1"]),
            "Solder" => assert_eq!(topology.hole_net["perf.A1"], topology.hole_net["perf.B1"]),
            "Unseat" => assert!(topology.pin_hole.is_empty()),
            _ => unreachable!(),
        }
        record(out, "ecad-prototype", &member, &result, reason);
        for field in ["source_digest", "prototype", "prototype_revision", "prototype_digest"] {
            request[field] = result[field].clone();
        }
    }
    // A separate parent-operation receipt checks continuation on a real child
    // candidate, including the stale source, prototype revision and digest.
    request["command"] = json!({"Solder":{"ends":["perf.A1","perf.B1"],"connected":false}});
    for field in ["revision", "prototype_revision", "prototype_id", "source_digest", "prototype_digest"] {
        let mut stale = request.clone();
        stale[field] = if field.ends_with("digest") { json!("stale") } else { json!(0) };
        assert!(run(engine, &stale).await.is_err(), "stale {field}");
    }
    let restored = run(engine, &request).await.unwrap();
    assert_ne!(restored["hole_net"]["perf.A1"], restored["hole_net"]["perf.B1"]);
    assert_eq!(restored["previous_prototype_digest"], request["prototype_digest"]);
    record(out, "engineering", "prototype", &restored, "stale bench or source");
}

async fn catalogue(engine: &Engine, out: &mut Receipts) {
    let home = tempfile::tempdir().unwrap();
    let path = fixture::build(home.path()).await.unwrap();
    let mut library = Catalogue::open(&path, fixture::profile().unwrap(), fixture::roots(home.path()))
        .await.unwrap();
    let fetched = library.fetch("Diodes", "LED-RED-0603").await.unwrap();
    library.close().await.unwrap();
    let fork = Fork::new(fetched.package()).unwrap();
    let part = fork.part().unwrap();
    // The KiCad LED symbol declares a passive cathode. It may be the
    // reference point in a local circuit but cannot become a logic input.
    assert_eq!(part.terminals[&1].role, Role::Passive);
    let role = Role::ReferenceSource;
    let instance =
        |name: &str, x| Instance::placed(1, 1, name.into(), [x, 5000000], [x, 7000000]);
    let source = Document::new(114, Design {
        parts: BTreeMap::from([(1, part)]),
        instances: BTreeMap::from([(1, instance("D1", 10000000)), (2, instance("D2", 20000000))]),
        modules: BTreeMap::from([(1, Module { parent: None, ports: BTreeMap::new() })]),
        nets: BTreeMap::new(), wires: BTreeMap::new(),
        board: Board { min: [0,0], max: [30000000,14000000], copper: BTreeMap::new() },
    }).unwrap();
    let initial = json!({"operation":"catalogue-fork","part":1,"source":source,"revision":source.revision(),
        "fork":fork,"fork_version":fork.version()});
    let pad = |p: &str, to: &str| LocalEdit::Pad { pin:p.into(), pad:to.into() };
    for edits in [vec![pad("1","2")], vec![pad("1","2"),pad("2","1"),pad("2","1")]] {
        let (mut trial, mut doc) = (fork.clone(), source.clone());
        assert!(trial.edit_all(&mut doc, 1, edits).is_err());
        assert_eq!(trial.save().unwrap(), fork.save().unwrap());
        assert_eq!(doc.save().unwrap(), source.save().unwrap());
    }
    for (edit, bad, reason) in [
        (json!({"ModelPin":{"pin":"1","model_pin":"K"}}),
         json!({"ModelPin":{"pin":"1","model_pin":"A"}}), "duplicate model terminal"),
        (json!({"Pad":{"pin":"1","pad":"2"}}),
         json!({"Pad":{"pin":"1","pad":"2"}}), "partial footprint permutation"),
        (json!({"Role":{"pin":"1","role":role}}),
         json!({"Role":{"pin":"missing","role":role}}), "unknown symbol pin"),
        (json!({"Field":{"name":"assembly","value":"north"}}),
         json!({"Field":{"name":"","value":"north"}}), "unnamed catalogue field"),
    ] {
        let member = edit.as_object().unwrap().keys().next().unwrap().clone();
        let mut query = initial.clone();
        query["edit"] = edit;
        let mut denied = initial.clone();
        denied["edit"] = bad;
        if member == "Pad" {
            query["same_revision"] = json!([{"Pad":{"pin":"2","pad":"1"}}]);
        } else if member == "Role" {
            let mut incompatible = query.clone();
            incompatible["edit"]["Role"]["role"] = json!(Role::Input);
            let refusal = run(engine, &incompatible).await.unwrap_err();
            assert!(refusal.contains("incompatible pin role"), "{refusal}");
        }
        let result = pair(engine, &query, &denied, reason).await;
        let updated = Fork::reopen(&serde_json::to_vec(&result["fork"]).unwrap()).unwrap();
        let doc = Document::reopen(&serde_json::to_vec(&result["document"]).unwrap()).unwrap();
        assert_eq!(updated.pin(), fork.pin());
        assert_eq!(updated.version(), fork.version() + 1);
        assert_eq!(doc.revision(), source.revision() + 1);
        assert_eq!(result["instances"], json!([1,2]));
        assert_ne!(result["fork_digest"], result["previous_fork_digest"]);
        for instance in [1, 2] {
            let selected = doc.design().select(Pin { instance, terminal: 1 }).unwrap();
            match member.as_str() {
                "ModelPin" => assert_eq!(selected.model_pin, Some("K")),
                "Pad" => {
                    assert_eq!(selected.footprint_pad, "2");
                    let other = doc.design().select(Pin { instance, terminal: 2 }).unwrap();
                    assert_eq!(other.footprint_pad, "1");
                }
                "Role" => assert_eq!(doc.design().parts[&1].terminals[&1].role, role),
                "Field" => assert_eq!(updated.local().fields[&Key::Field("assembly".into())], "north"),
                _ => unreachable!(),
            }
        }
        if member == "ModelPin" {
            query["source"] = result["document"].clone();
            query["source_digest"] = result["digest"].clone();
            query["edit"] = json!({"Field":{"name":"assembly","value":"west"}});
            for field in ["revision", "fork", "fork_digest", "fork_version"] {
                query[field] = result[field].clone();
            }
            for field in ["revision", "fork_version", "source_digest", "fork_digest"] {
                let mut stale = query.clone();
                stale[field] = if field.ends_with("digest") { json!("stale") } else { json!(0) };
                assert!(run(engine, &stale).await.is_err(), "stale {field}");
            }
            let next = run(engine, &query).await.unwrap();
            let persisted = Fork::reopen(&serde_json::to_vec(&next["fork"]).unwrap()).unwrap();
            assert_eq!(persisted.version(), updated.version() + 1);
            assert_eq!(persisted.local().fields[&Key::Field("assembly".into())], "west");
            assert_eq!(persisted.part().unwrap().terminals[&1].model_pin.as_deref(), Some("K"));
            record(out, "engineering", "catalogue-fork", &next, "stale catalogue fork or source");
        }
        record(out, "ecad-fork", &member, &result, reason);
    }
}
