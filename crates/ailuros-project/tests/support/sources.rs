//! Small source envelopes for registry discovery. Domain-specific assertions
//! live with the writers. The campaign runs use their actual session codecs.
use std::collections::BTreeMap;

use lince_ailuros_project::{
    acceptance::campaign::{Run, Sample, freeze, plan, record},
    logic::{CHOICE, Choice, Programming, RECORD},
    session::{Seed, Session},
};
use serde_json::json;

pub(super) fn examples(files: &mut BTreeMap<String, Vec<u8>>) {
    let (mut session, _) = Session::new_project("Bench", Seed::Assembly).unwrap();
    let proposed = super::sample::fixture(&session, "registration");
    freeze(&mut session, &proposed).unwrap();
    let (_, link) = plan(&session, &proposed.id).unwrap();
    let measured = Run {
        id: "low".into(),
        plan: link,
        operator: "R".into(),
        recorded: "bench low".into(),
        instrument: "jig".into(),
        actual: "flat wood".into(),
        duration_ns: 20,
        trace: vec![Sample {
            ns: 10,
            value: 1.6,
            error: 0.2,
        }],
    };
    record(&mut session, &measured).unwrap();
    for path in [lince_ailuros_project::acceptance::campaign::Plan::path(&proposed.id), Run::path(&measured.id)]
    {
        files.insert(path.clone(), session.bytes_of(&path).unwrap().to_vec());
    }

    let hash = "a".repeat(64);
    files.insert(
        "logic/adder.sv".into(),
        b"module adder(input a,b,output sum); assign sum=a^b; endmodule\n".to_vec(),
    );
    let choice = Choice {
        schema: CHOICE.into(),
        study: "adder".into(),
        required: false,
        observation: "serial1".into(),
        digests: BTreeMap::from([(
            "logic/adder.sv".into(),
            lince_ailuros_project::session::sha256_hex(&files["logic/adder.sv"]),
        )]),
    };
    files.insert(
        Choice::path(&choice.study),
        serde_json::to_vec(&choice).unwrap(),
    );
    let programmed = Programming {
        id: "serial1".into(),
        study: "adder".into(),
        operator: "Operator".into(),
        recorded: "Synthetic bench".into(),
        serial: "board-1".into(),
        programmer: "fixture".into(),
        programmer_sha256: hash.clone(),
        image_sha256: hash.clone(),
        readback_sha256: hash.clone(),
        offline: true,
        method: "independent readback".into(),
        tile_run: "tile".into(),
        energy_run: "energy".into(),
    };
    files.insert(
        Programming::path(&programmed.id),
        serde_json::to_vec(&json!({"schema":RECORD,"body":programmed})).unwrap(),
    );
    let component = json!({
        "schema":"ailuros.component/1","id":"R","symbol":"R","family":"resistor","revision":"1",
        "manufacturer":"Fixture","reference":"R1","function":"sense divider","measured":[],"ratings":[],
        "orders":[{"code":"R-A","package":"0603","available":"unknown","source":"fixture"}],
        "assets":[{"kind":"Symbol","path":"electronics/Head.kicad_sym","digest":hash,"revision":"1",
            "attribution":"Designer","evidence":"original","rights":{"license":null,"local_use":"Allowed","redistribute":"NotStated"},
            "modify":"Allowed","manufacture":"Allowed"}]
    });
    let mut alternate = component.clone();
    alternate["revision"] = json!("2");
    alternate["orders"][0]["code"] = json!("R-B");
    let change = json!({"schema":"ailuros.substitution/1","id":"change","from":component,
        "original_code":"R-A","to":alternate,"order":"R-B","selection":["R1"],
        "review":{"part":[],"assets":[],"blocked":[]},"impact":[],"previous":{},"reviewed":["symbol"]});
    let key = json!({"kind":"thermal","id":"plate"});
    for (path, body) in [
        (
            "materials/stock.json",
            json!({"schema":"ailuros.stock/1","cuts":[]}),
        ),
        (
            "materials/paths.json",
            json!({"schema":"ailuros.material-paths/1","targets":{}}),
        ),
        ("electronics/components/R.component.json", component),
        ("electronics/components/change.substitution.json", change),
        (
            "experiments/thermal.plate.study.json",
            json!({"schema":"ailuros.study/1","key":key,"data":{"ambient_k":293.15}}),
        ),
        (
            "experiments/thermal.plate.field.json",
            json!({"schema":"ailuros.field/1","key":key,"producer":"fixture","inputs":{},"data":{"average_k":294.35},"points":[]}),
        ),
        (
            "experiments/plate.mount.json",
            json!({"schema":"ailuros.mount/1","part":"mechanical/plate.json","source_face":"volume",
            "faces":["left","right","bottom","top"],"force_n":10.0,"start_k":293.15,"heat":"none","source_w":0.0,"duration_s":1.0,"top_k":293.15,"refinement":1}),
        ),
        (
            "experiments/plate.mount-fields.json",
            json!({"schema":"ailuros.mount-fields/1","recipe_hash":hash,
            "inputs":{},"axis":[1.0,0.0,0.0],"geometry_hash":hash,"material_hash":hash,"settings_hash":hash,
            "summary":"Fixture","grid":[1,1,1],"displacement_mm":[0.01],"temperatures_k":[],"regions":{}}),
        ),
    ] {
        files.insert(path.into(), serde_json::to_vec(&body).unwrap());
    }
}
