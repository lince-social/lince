use super::*;
use lince_content::harness::StageDouble;

fn studio(size: [f32; 2], id: &'static str, fiote: bool) -> (StageDouble, Rc<Studio>) {
    let host = Rc::new(std::cell::OnceCell::new());
    let mounted = host.clone();
    let stage = test_stage(
        size,
        Rc::new(move |w, item, root| {
            install(w);
            let h = w.ext::<Hub>().unwrap();
            h.owner.replace("rme".into());
            for (i, id) in ["rme", "rother", "rfiote"].into_iter().enumerate() {
                h.looks.borrow_mut().insert(
                    id.into(),
                    Appearance {
                        portrait: Some(Recipe::seeded(i as u32)),
                        ..Default::default()
                    },
                );
            }
            let s = Studio::new(w, item);
            let frame = w.node(
                root,
                NodeKind::Box,
                LayoutStyle::default().fixed(60., 60.),
                Visual::NONE,
            );
            s.mount(w, root, frame);
            s.launch(w, id, "Sample", fiote, false);
            assert!(mounted.set(s).is_ok());
        }),
    );
    (stage, host.get().unwrap().clone())
}
fn requests(w: &World) -> Vec<Request> {
    w.store
        .out
        .iter()
        .filter_map(|r| {
            let lince_content::bus::Request::Run { spec, .. } = r else {
                return None;
            };
            serde_json::from_str(spec.strip_prefix(PREFIX)?).ok()
        })
        .collect()
}
#[test]
fn editor_history_and_fiote_target() {
    let (mut stage, s) = studio([960., 730.], "rfiote", true);
    stage.click(Role::Button, "Iridescence Generator").unwrap();
    assert_eq!(s.state.borrow().draft.recipe.seed, 2);
    stage.click(Role::Button, "New seed").unwrap();
    let seed = s.state.borrow().draft.recipe.seed;
    stage.click(Role::Button, "Undo · Ctrl+Z").unwrap();
    assert_eq!(s.state.borrow().draft.recipe.seed, 2);
    stage.click(Role::Button, "Redo · Ctrl+Shift+Z").unwrap();
    assert_eq!(s.state.borrow().draft.recipe.seed, seed);
    stage.click(Role::Button, "Apply…").unwrap();
    assert!(stage.find(Role::Button, "Both").is_none());
    stage.click(Role::Button, "Apply").unwrap();
    let requests = requests(stage.w());
    let Some(Request::Apply {
        owner,
        target,
        value,
    }) = requests.last()
    else {
        panic!("missing request")
    };
    assert_eq!(owner, "rme");
    assert_eq!(target, "rfiote");
    assert_eq!(value.portrait.as_ref().unwrap().seed, seed);
    assert!(value.coat.is_none());
}
#[test]
fn copies_the_original_recipe_in_one_action() {
    let (mut stage, s) = studio([450., 660.], "rother", false);
    assert!(stage.find(Role::Button, "Parameters").is_some());
    stage.click(Role::Button, "Copy").unwrap();
    let requests = requests(stage.w());
    let Some(Request::Library { owner, library }) = requests.last() else {
        panic!("missing save")
    };
    assert_eq!(owner, "rme");
    assert_eq!(library.entries[0].recipe, Recipe::seeded(1));
    assert!(library.valid());
    assert_eq!(s.state.borrow().target(owner), "rme");
}
#[test]
fn range_history_and_placement() {
    let mut e = Edit::default();
    let saved = e.draft.clone();
    let mut r = saved.recipe.clone();
    r.settings[0].range(-55, -32);
    r.settings[0].locked = true;
    let mut d = Draft::new(
        r,
        Placement {
            x: -30,
            y: 70,
            scale: 190,
            angle: 47,
            eyes: 0xffffff,
        },
    );
    d.motion.targets[1] = Some(51);
    d.recipe.drift = 0.7;
    e.draft = d.clone();
    e.remember(saved.clone());
    e.step(false);
    assert!(e.draft == saved);
    e.step(true);
    assert!(e.draft == d);
    let p = d.placement.project(256);
    for i in 0..256 * 256 {
        assert!(p(i).into_iter().all(|x| (0.0..=1.0).contains(&x)))
    }
    let a = Appearance {
        portrait: Some(d.recipe),
        coat: Some(saved.recipe),
        placement: d.placement,
    };
    let json = serde_json::to_value(&a).unwrap();
    assert_eq!(serde_json::from_value::<Appearance>(json).unwrap(), a);
}

#[test]
fn bounded_drag_caches_current_and_releases_without_batches() {
    let (mut stage, s) = studio([950., 730.], "rme", false);
    let index = ORDER[0];
    s.state.borrow_mut().draft.recipe.settings[index].range(-1, 1);
    stage.click(Role::Button, "Iridescence Generator").unwrap();
    let before = s.state.borrow().draft.clone();
    let slider = stage.find(Role::Slider, WEIGHTS[index].label).unwrap();
    let handler = stage.w().rows.handlers[&slider]
        .value
        .as_ref()
        .unwrap()
        .1
        .clone();
    handler(stage.w(), slider, [0., 0.], ValuePhase::Begin);
    stage.pump();
    let ready = s.state.borrow().sweep.as_ref().unwrap().ready.len();
    assert_eq!(ready, 3);
    handler(stage.w(), slider, [0.5, 0.], ValuePhase::Move);
    stage.pump();
    assert_eq!(s.state.borrow().draft.recipe.settings[index].value, 0);
    handler(stage.w(), slider, [0.5, 0.], ValuePhase::End);
    stage.pump();
    s.end_sweep(stage.w(), false);
    stage.pump();
    assert!(s.state.borrow().sweep.is_none());
    assert!(s.state.borrow().batches.is_empty());
    assert_eq!(s.state.borrow().undo.len(), 1);
    s.history(stage.w(), false);
    stage.pump();
    assert!(s.state.borrow().draft == before);
    let slider = stage.find(Role::Slider, WEIGHTS[index].label).unwrap();
    let handler = stage.w().rows.handlers[&slider]
        .value
        .as_ref()
        .unwrap()
        .1
        .clone();
    handler(stage.w(), slider, [0., 0.], ValuePhase::Begin);
    assert!(s.cancel_sweep(stage.w()));
    stage.pump();
    assert!(s.state.borrow().draft == before);
}
#[test]
fn reuse_a_photos_controls_without_replacing_the_current_seed() {
    let (mut stage, s) = studio([1100., 766.], "rme", false);
    stage.click(Role::Button, "Iridescence Generator").unwrap();
    let mut expected = s.state.borrow().draft.recipe.clone();
    expected.settings[0].range(30, 46);
    expected.colors = vec![0x674443, 0x09654f];
    s.state.borrow_mut().draft.recipe = expected.clone();
    stage.click(Role::Button, "Generations").unwrap();
    s.state.borrow_mut().draft.recipe = Recipe::seeded(0);
    stage
        .click(Role::Button, "Inspect batch 1 picture 1")
        .unwrap();
    stage
        .click(Role::Button, "Use settings and colors")
        .unwrap();
    assert_eq!(s.state.borrow().draft.recipe, expected);
    stage.click(Role::Button, "Undo · Ctrl+Z").unwrap();
    assert_eq!(s.state.borrow().draft.recipe, Recipe::seeded(0));
}
#[test]
fn gallery_and_independent_assignment() {
    let (mut stage, s) = studio([1040., 766.], "rme", false);
    stage.click(Role::Button, "Iridescence Generator").unwrap();
    stage.click(Role::Button, "Generations").unwrap();
    assert_eq!(s.state.borrow().batches.len(), 1);
    stage
        .click(Role::Button, "Inspect batch 1 picture 1")
        .unwrap();
    stage.click(Role::Button, "Next photo").unwrap();
    assert_eq!(s.state.borrow().route, Route::Inspect(0, 1));
    stage.click(Role::Button, "Edit").unwrap();
    assert!(!s.state.borrow().playing);
    stage.click(Role::Button, "Fit coat").unwrap();
    stage.click(Role::Button, "Apply…").unwrap();
    stage.click(Role::Button, "Lynx").unwrap();
    stage.click(Role::Button, "Apply").unwrap();
    let requests = requests(stage.w());
    let Some(Request::Apply {
        owner,
        target,
        value,
    }) = requests.last()
    else {
        panic!("missing request")
    };
    assert_eq!(owner, target);
    assert_eq!(value.portrait, Some(Recipe::seeded(0)));
    assert_eq!(value.coat.as_ref(), Some(&s.state.borrow().draft.recipe));
}
#[test]
fn settings_stop_live_views_without_modifying_the_recipe() {
    let (mut stage, s) = studio([900., 692.], "rme", false);
    let h = stage.w().ext::<Hub>().unwrap();
    h.library.borrow_mut().animate = Some(false);
    let saved = Recipe {
        live: true,
        ..Recipe::seeded(98)
    };
    h.looks.borrow_mut().get_mut("rme").unwrap().portrait = Some(saved.clone());
    assert!(!h.allowed(stage.w()));
    stage.click(Role::Button, "Iridescence Generator").unwrap();
    stage.click(Role::Button, "Live").unwrap();
    assert!(s.state.borrow().playing);
    stage.click(Role::Button, "Pause").unwrap();
    assert!(!s.state.borrow().playing);
    s.close(stage.w());
    stage.pump();
    assert_eq!(h.current("rme").portrait, Some(saved.clone()));
    let (mut second, other) = studio([690., 680.], "rother", false);
    let viewer = second.w().ext::<Hub>().unwrap();
    viewer.library.borrow_mut().animate = Some(true);
    viewer
        .looks
        .borrow_mut()
        .get_mut("rother")
        .unwrap()
        .portrait = Some(saved.clone());
    other.close(second.w());
    second.pump();
    other.launch(second.w(), "rother", "Other", false, false);
    second.pump();
    assert!(viewer.allowed(second.w()));
    assert!(!h.allowed(stage.w()));
    assert_eq!(other.state.borrow().draft.recipe, saved);
    assert!(!other.state.borrow().playing);
    s.launch(stage.w(), "rme", "Own", false, false);
    stage.pump();
    assert_eq!(s.state.borrow().draft.recipe, saved);
    assert!(!s.state.borrow().playing);
}

#[test]
fn owned_profile_and_lynx_inside_xeno() {
    let mounted = Rc::new(std::cell::OnceCell::new());
    let host = mounted.clone();
    let mut stage = test_stage(
        [1030., 710.],
        Rc::new(move |w, item, root| {
            install(w);
            let h = w.ext::<Hub>().unwrap();
            h.owner.replace("rme".into());
            h.looks
                .borrow_mut()
                .insert("rme".into(), Appearance::default());
            let panel = Panel::new(w, item, "", "", "");
            (panel.builder())(w, item, root);
            assert!(host.set(panel).is_ok());
        }),
    );
    let p = mounted.get().unwrap();
    stage.click(Role::Button, "My lynx").unwrap();
    stage.click(Role::Button, "Fit coat").unwrap();
    let pattern = stage.find(Role::Image, "Pattern").unwrap();
    let lynx = stage.find(Role::Image, "3D lynx").unwrap();
    assert!(stage.visible(pattern) && stage.visible(lynx));
    let left = stage.node_rect(pattern).unwrap();
    let right = stage.node_rect(lynx).unwrap();
    assert_eq!(left[1..], right[1..]);
    assert!(left[0] + left[2] < right[0]);
    assert!(stage.find(Role::Button, "Done").is_some());
    stage.click(Role::Button, "Lie down").unwrap();
    stage.click(Role::Button, "Turn right").unwrap();
    stage.click(Role::Button, "Lynx eye color").unwrap();
    stage.click(Role::Button, "Use color").unwrap();
    assert!(p.studio.state.borrow().lie);
    stage.click(Role::Button, "Back").unwrap();
    assert!(!p.studio.active(stage.w()));
    assert!(stage.find(Role::Button, "My profile").is_some());
}

#[test]
fn library_roundtrips_and_deletion_is_independent() {
    use lince_content::bus::{Body, Envelope, Receipt, Reply, Request as Message};
    let (mut stage, s) = studio([954., 720.], "rme", false);
    let answer = |stage: &mut StageDouble| {
        let w = stage.w();
        let (id, library) = w
            .store
            .out
            .iter()
            .rev()
            .find_map(|r| {
                let Message::Run { spec, id, .. } = r else {
                    return None;
                };
                let Request::Library { library, .. } =
                    serde_json::from_str(spec.strip_prefix(PREFIX)?).ok()?
                else {
                    return None;
                };
                Some((*id, library))
            })
            .unwrap();
        let value = Response {
            owner: "rme".into(),
            target: String::new(),
            library: Some(library),
            appearance: Appearance::default(),
            picture: None,
            path: None,
        };
        w.apply_envelope(&Envelope {
            stamp: 1,
            body: Body::Receipt(Receipt::Done {
                id,
                result: Ok(Some(Reply::new(value))),
            }),
        });
        stage.pump();
    };
    stage.click(Role::Button, "Iridescence Generator").unwrap();
    stage.click(Role::Button, "Save preset").unwrap();
    stage.click(Role::Button, "Save preset").unwrap();
    answer(&mut stage);
    let h = stage.w().ext::<Hub>().unwrap();
    assert_eq!(h.library.borrow().entries.len(), 1);
    stage.click(Role::Button, "Presets").unwrap();
    stage.click(Role::Button, "Rename preset").unwrap();
    stage.click(Role::Button, "Rename").unwrap();
    answer(&mut stage);
    stage.click(Role::Button, "Delete preset").unwrap();
    stage.click(Role::Button, "Cancel").unwrap();
    assert_eq!(h.library.borrow().entries.len(), 1);
    stage.click(Role::Button, "Delete preset").unwrap();
    stage.click(Role::Button, "Delete").unwrap();
    answer(&mut stage);
    assert!(h.library.borrow().entries.is_empty());
    assert_eq!(
        s.state.borrow().draft.recipe,
        h.current("rme").portrait.unwrap()
    );
}

#[test]
fn export_retains_the_square_seed_and_drift() {
    let mut r = Recipe::seeded(42);
    r.drift = 0.125;
    let bytes = png(&r).unwrap();
    let image = image::load_from_memory(&bytes).unwrap().into_rgba8();
    assert_eq!(image.dimensions(), (1024, 1024));
    for (x, y) in [(0, 0), (0, 1023), (1023, 0), (1023, 1023), (494, 330)] {
        let pixel = image.get_pixel(x, y);
        let local = lince_iridescence::probe(&r.frame(), [x, y].map(|p| (p as f32 + 0.5) / 1024.));
        assert_eq!(pixel.0[3], 255);
        assert!(
            local
                .rgb
                .iter()
                .zip(&pixel.0)
                .all(|(a, b)| a.abs_diff(*b) < 5)
        );
    }
}
