//! Small source envelopes for registry discovery. Domain-specific assertions
//! live with the writers. The campaign runs use their actual session codecs.
use std::collections::BTreeMap;
#[path = "body.rs"]
mod body;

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
    let xml = body::description(false, false);
    let archive = body::pack(&[("modelDescription.xml", xml.as_bytes())]);
    let sha = lince_ailuros_project::session::sha256_hex(&archive);
    files.insert(lince_ailuros_project::fmi::package::path(&sha), archive);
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
            "evidence/repeat-divider.comparison.json",
            json!({"schema":"ailuros.divider-comparison/1","experiment":"divider-op",
                "version":"fixture","launcher_sha256":hash,"platform":"fixture",
                "inputs":{"experiments/divider-op.json":hash},"original_producer":"fixture",
                "original_launcher":null,"saved":{"sense_v":2.5,"source_a":-0.0025},
                "observed":{"sense_v":2.5,"source_a":-0.0025},
                "expected":{"sense_v":2.5,"source_a":-0.0025},
                "limits":{"sense_v":0.001,"source_a":0.000001},
                "difference":{"sense_v":0.0,"source_a":0.0},"agrees":true}),
        ),
        (
            "experiments/physical-trials/plate.json",
            json!({"schema":"ailuros.physical-trial/1","body":{
                "id":"plate","kind":"heat","study":"plate","specimen":"plate-1",
                "quantity":"temperature","unit":"K","at_ns":500,"tolerance":1.0,
                "revision":"lab","producer":"fixture","input_basis":hash,
                "inputs":{"experiments/heat.plate.study.json":hash}
            }}),
        ),
        (
            "evidence/physical-trials/reading.json",
            json!({"schema":"ailuros.physical-reading/1","body":{
                "id":"reading","trial":"plate","trial_sha256":hash,"value":294.15,
                "acquisition":{"instrument":"probe","configuration":"K type",
                    "uncertainty":0.1,"at_unix_ms":1700000000000_u64,"unit":"K"}
            }}),
        ),
        (
            "experiments/attempts/heat.plate/00000000000000000001-0.json",
            json!({"schema":"ailuros.study-attempt/1","key":{"kind":"heat","id":"plate"},
                "sequence":1,"recipe":hash,"state":"started"}),
        ),
        (
            "experiments/producing-tools.json",
            json!({"schema":"ailuros.producing-tools/1","selected":{"experiments/heat.plate.field.json":"fixture"}}),
        ),
        (
            "experiments/heat.plate.retention.json",
            json!({"schema":"ailuros.study-retention/1","key":{"kind":"heat","id":"plate"},
                "omit":false,"output_sha256":hash,"basis":hash,"bytes":40,
                "inputs":{"experiments/heat.plate.study.json":hash},"producer":"fixture",
                "calculation":{"schema":"ailuros.calculation/1","platform":"fixture",
                    "method":"heat","finished":true,"settings":{"ambient_k":293.15},
                    "mesh":{"cells":1},"boundaries":[],"loads":[],"contact":[],
                    "time":{"duration_ns":500},"errors":[]}
            }),
        ),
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
