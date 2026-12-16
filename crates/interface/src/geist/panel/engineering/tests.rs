use super::*;
use lince_content::{
    harness::{StageDouble, headless_content},
    rows::Role,
    vocab::Lod,
};

fn activate(stage: &mut StageDouble, label: &str) {
    let n = stage.find(Role::Button, label).unwrap_or_else(|| panic!("missing {label}"));
    let w = stage.w();
    let click = w.rows.handlers[&n].click.clone().unwrap();
    assert!(w.perform_action(&click, n));
    stage.pump();
}

// The client uses the registered method's real bytes. Cell owner tests
// independently cover the subprocess, confinement policy and receipt.
fn review(input: &Value) -> Value {
    let bytes = serde_json::to_vec(input).unwrap();
    let output = (METHOD.run)(&bytes, &[]).unwrap();
    let result: Value = serde_json::from_slice(&output).unwrap();
    json!({"method":METHOD.name,"input":blake3::hash(&bytes).to_hex().to_string(),
        "output":blake3::hash(&output).to_hex().to_string(),"result":result})
}

#[test]
fn engineering_choices_create_editable_reviewed_actions_and_reject_a_stale_board() {
    let (content, block) =
        headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
    let mut stage = StageDouble::new(content, block, [1280., 1600.]);
    let editor = Rc::new(std::cell::Cell::new(None));
    let mount = editor.clone();
    stage.w().add_item(1, "Engineering", Rc::new(move |w, _, root| {
        mount.set(Some(super::super::build(w, root, None)));
    }));
    stage.place(1, [0., 0.], [1200., 1560.], Lod::Live);
    stage.attach();
    stage.pump();
    let e = editor.get().unwrap();
    activate(&mut stage, "Engineering studies");
    let form = stage.find(Role::TextInput, "Study input").unwrap();
    for (i, (label, expected)) in [
        ("Die", examples::die()),
        ("Fastener", examples::fastener()),
        ("Board", examples::board()),
    ].into_iter().enumerate() {
        activate(&mut stage, label);
        let input = parse(stage.w(), form).unwrap();
        assert_eq!(input, expected);
        activate(&mut stage, "Add study action");
        let draft = parse(stage.w(), e.draft).unwrap();
        let action = &draft["actions"][i];
        assert_eq!(action["review"], true);
        assert_eq!(action["call"]["owner"], "laboratory");
        assert_eq!(action["call"]["member"], "study");
        assert_eq!(action["call"]["args"], study(input.clone()));
        let reply = review(&input);
        let result = &reply["result"];
        match label {
            "Die" => {
                assert_eq!(result["electrical_pass"], true);
                assert!((result["response"]["series_ohm"].as_f64().unwrap() - 504.).abs() < 1e-3);
            }
            "Fastener" => {
                assert_eq!(result["fit"]["face"], 8);
                assert_eq!(result["fit"]["folding_clearance_mm"], 1.);
                assert_eq!(result["assembly"]["stock"]["remaining_mm"], 8.);
                assert_eq!(result["assembly"]["products"][1]["bolt"]["face"], 6);
            }
            "Board" => {
                assert_eq!(result["electrical_pass"], true);
                let mut stale = input.clone();
                stale["edits"][2]["at"][0] = json!(12_000_000);
                stage.w().set(e.reply, Arc::new(reply.clone()));
                put(stage.w(), form, &stale);
                activate(&mut stage, "Use revised board");
                assert_eq!(parse(stage.w(), form).unwrap(), stale);
                put(stage.w(), form, &input);
                activate(&mut stage, "Use revised board");
                let next = parse(stage.w(), form).unwrap();
                assert_eq!(next["edits"], json!([]));
                assert_eq!(next["source"], result["document"]);
                assert_eq!(next["source_digest"], result["digest"]);
                assert_eq!(next["revision"], 2);
                assert_eq!(review(&next)["result"]["digest"], result["digest"]);
            }
            _ => unreachable!(),
        }
    }
}
