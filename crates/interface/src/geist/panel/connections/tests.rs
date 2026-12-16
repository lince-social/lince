use super::*;
use lince_content::{
    harness::{StageDouble, headless_content},
    rows::Role,
    vocab::Lod,
};

fn activate(w: &mut World, role: Role, name: &str) {
    // Menus are built as separate popup items. Exercise the owned handler
    // before returning to the editor, including the actual selected index.
    let node = w
        .rows
        .semantics
        .iter()
        .find_map(|(&n, data)| {
            (w.rows.is_live(n) && data.role == role && data.name.as_deref() == Some(name))
                .then_some(n)
        })
        .unwrap_or_else(|| panic!("Missing {name}"));
    let click = w.rows.handlers[&node].click.clone().unwrap();
    assert!(w.perform_action(&click, node));
}

#[test]
fn a_jump_uses_the_entered_floor_and_a_triangle_ignores_it() {
    let (content, block) =
        headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
    let mut stage = StageDouble::new(content, block, [1280., 4096.]);
    let editor = Rc::new(std::cell::Cell::new(None));
    let mount = editor.clone();
    stage.w().add_item(
        1,
        "Behaviors",
        Rc::new(move |w, _, root| {
            mount.set(Some(super::super::build(w, root, None)));
        }),
    );
    stage.place(1, [0., 0.], [1200., 4000.], Lod::Live);
    stage.attach();
    stage.pump();
    let e = editor.get().unwrap();
    for label in ["Behavior connections", "Object motion"] {
        activate(stage.w(), Role::Button, label);
        stage.pump();
    }
    let operation = stage.find(Role::TextInput, "Operation").unwrap();
    let floor = stage.find(Role::TextInput, FLOOR_LABEL).unwrap();
    let target = stage
        .find(Role::TextInput, "Occurrence on the bench")
        .unwrap();
    let duration = stage
        .find(Role::TextInput, "Duration in seconds, maximum 60")
        .unwrap();
    let w = stage.w();
    put(w, operation, &json!({"subject":"test-bench"}));
    w.set_field_text(target, "elevated body");
    w.set_field_text(duration, "invalid move duration");
    assert_eq!(look::field_text(w, floor), "0");
    activate(w, Role::ComboBox, "Action");
    activate(w, Role::Button, "Add momentum");
    let empty = parse(w, e.draft).unwrap();
    for invalid in ["", "1 metre", "NaN", "inf", "-100001"] {
        w.set_field_text(floor, invalid);
        activate(w, Role::Button, "Add motion to this behavior");
        assert_eq!(parse(w, e.draft).unwrap(), empty);
        assert!(w.peek(e.status).unwrap().contains("floor height"));
    }
    w.set_field_text(floor, " 1.0 ");
    activate(w, Role::Button, "Add motion to this behavior");
    let draft = parse(w, e.draft).unwrap();
    let call = &draft["actions"][0]["call"];
    assert_eq!(call["subject"], "test-bench");
    assert_eq!(call["member"], "bench/motion");
    assert_eq!(call["args"]["selection"], "elevated body");
    assert_eq!(call["args"]["settings"]["program"]["floor_z_m"], 1.);
    assert_eq!(
        call["args"]["settings"]["program"]["cues"][0]["operation"]["add_momentum"]["impulse_ns"],
        json!([0, 0, 12.0])
    );
    w.set_field_text(floor, "unused");
    activate(w, Role::ComboBox, "Action");
    activate(w, Role::Button, "Triangle with one full turn");
    activate(w, Role::Button, "Add motion to this behavior");
    let draft = parse(w, e.draft).unwrap();
    let triangle = &draft["actions"][1]["call"]["args"]["settings"]["program"];
    assert_eq!(triangle["cues"].as_array().unwrap().len(), 3);
    assert!(triangle.get("floor_z_m").is_none());
}
