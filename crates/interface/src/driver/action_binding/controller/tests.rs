use super::*;
use lince_content::harness::{StageDouble, headless_content};
use lince_laboratory::geist::control::{Deployment, model::Model, store::Preview};

fn request() -> [String; 4] {
    ["1", "0.5", "1", ""].map(String::from)
}

#[test]
fn review_then_apply_and_release_return_the_real_activity_to_manual_input() {
    let temp = tempfile::tempdir().unwrap();
    let (content, block) =
        headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
    let mut stage = StageDouble::new(content, block, [860., 720.]);
    crate::driver::bench_castle::install(stage.w(), temp.path());
    let cfg = Config::default();
    let owner = Rc::new(RefCell::new(Binding::new(&cfg).unwrap()));
    owner.borrow_mut().invoke(0.2).unwrap();
    let pid = Pid::generate();
    let reader = owner.clone();
    let writer = owner.clone();
    let serial = Rc::new(Cell::new(0));
    let panel = Panel::new(
        stage.w(),
        serial,
        Rc::new(move |_| reader.borrow().observe(pid, &cfg)),
        Rc::new(move |_, v| writer.borrow_mut().invoke(v).map(|_| ())),
    );
    let dir = temp.path().join("geist");
    panel.request(stage.w(), EXAMPLE, request()).unwrap();
    stage.pump();
    let example = store::recording(&dir).unwrap();
    assert_eq!(example.rows[0].input, vec![0.2, 160., 800.]);
    assert_eq!(example.rows[0].target, vec![0.5]);
    let d = Deployment::direct(
        example.snapshot.schema.clone(),
        Model::rule("x0 + 0.3", 3, 1).unwrap(),
        10_000_000_000,
    )
    .unwrap();
    let preview = Preview::run(&d, &example.snapshot).unwrap();
    store::keep(&dir, None, &d, &preview, "typed controller", || false).unwrap();

    for i in 0..3 {
        panel.request(stage.w(), REVIEW, request()).unwrap();
        stage.pump();
        assert_eq!(owner.borrow().level, 0.2);
        panel.request(stage.w(), RUN, request()).unwrap();
        if i == 2 {
            panel.manual(stage.w());
            owner.borrow_mut().invoke(0.85).unwrap();
            stage.pump();
            assert_eq!(
                owner.borrow().level,
                0.85,
                "cancelled jobs never override native requests"
            );
            break;
        }
        stage.pump();
        assert_eq!(owner.borrow().level, 0.5);
        if i == 0 {
            panel.stop(stage.w()).unwrap();
        } else {
            stage.w().run_timers(lince_wire::now_ns() + 11_000_000_000);
        }
        assert_eq!(owner.borrow().level, 0.2);
    }
}

#[test]
fn remapped_lamp_rejects_the_old_controller() {
    let pid = Pid::generate();
    let mut cfg = Config::default();
    let mut lamp = Binding::new(&cfg).unwrap();
    lamp.invoke(0.).unwrap();
    let snapshot = lamp.observe(pid, &cfg).unwrap();
    let d = Deployment::direct(
        snapshot.schema,
        Model::rule("0.5", 3, 1).unwrap(),
        20_000_000,
    )
    .unwrap();
    cfg.maximum_lumens = 500.;
    let mut new_lamp = Binding::new(&cfg).unwrap();
    new_lamp.invoke(0.).unwrap();
    let source = new_lamp.observe(pid, &cfg).unwrap();
    assert!(Policy::new(&d, &source, Mode::Shadow, "").is_err());
    assert!(Policy::new(&d, &source, Mode::Shadow, "relative.sock").is_err());
}
