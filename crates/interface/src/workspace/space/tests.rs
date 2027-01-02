use super::*;
use navigation::{camera, frames, pick};
use nucleus::canvas::declaration::Definition;

pub(super) fn sample() -> Space {
    let def = Definition::parse(include_str!(
        "../../../workspaces/Earth.sandbox/Workspace.lingua"
    ))
    .unwrap();
    *def.layout.environment.space.unwrap()
}

#[test]
fn full_trip_retains_the_millimetre_detail() {
    let s = sample();
    let mut v = s.destinations[0].view.clone();
    for dest in s
        .destinations
        .iter()
        .skip(1)
        .chain(s.destinations.iter().rev().skip(1))
    {
        let flight = Flight::new(&s, &v, dest.view.clone());
        for time in [0., 0.25, 0.5, 0.75, 1.] {
            let loc = flight.sample(time);
            assert!(loc.distance.is_finite());
            assert!(camera(&s, &loc).iter().all(|f| f.trans.is_finite()));
        }
        v = flight.sample(1.);
        assert_eq!(v, dest.view);
    }
    assert_eq!(v, s.destinations[0].view);
    let at = |name: &str| {
        s.destinations
            .iter()
            .find(|d| d.name.contains(name))
            .unwrap()
            .view
            .clone()
    };
    let detail = at("Millimetre");
    let ball = at("Ball");
    let anchor = s.nodes[detail.node].parent;
    assert_eq!(anchor, ball.node);
    assert_eq!(s.nodes[anchor].size, [0.04; 3]);
    assert_eq!(s.nodes[detail.node].size[0], 0.001);
    assert!((frames(&s, detail.node)[anchor].trans.length() - 0.02).abs() < 1e-15);
    assert_eq!(pick(&s, &detail, -V::Z), Some(detail.node));
    assert_eq!(pick(&s, &ball, -V::Z), Some(ball.node));
    let parked = Flight::new(&s, &v, detail.clone()).sample(0.52);
    let other = Flight::new(&s, &parked, at("Moon")).sample(1.);
    assert_eq!(Flight::new(&s, &other, detail.clone()).sample(1.), detail);
    let mut moved = s.clone();
    moved.nodes[1].position[0] += 1e26;
    assert_eq!(camera(&s, &detail)[anchor], camera(&moved, &detail)[anchor]);
}

#[test]
fn all_stops_render_within_stage_limits() {
    let s = sample();
    for d in &s.destinations {
        for size in [[960, 540], [1024, 1300]] {
            let draw = render::draw(&s, &d.view, size, false);
            let vertices = draw
                .instances
                .iter()
                .map(|i| i.mesh.vertices.len() + i.texels.len().div_ceil(7))
                .sum::<usize>();
            let indices = draw
                .instances
                .iter()
                .map(|i| i.mesh.indices.len())
                .sum::<usize>();
            assert!(
                (401..=300000).contains(&vertices),
                "{} · {vertices}",
                d.name
            );
            assert!((3..=1048576).contains(&indices), "{} · {indices}", d.name);
            for instance in draw.instances.iter() {
                let mesh = &instance.mesh;
                assert!(
                    mesh.vertices
                        .iter()
                        .all(|v| v.pos.iter().all(|x| x.is_finite())),
                    "{}",
                    d.name
                );
                assert!(
                    mesh.indices
                        .iter()
                        .all(|i| (*i as usize) < mesh.vertices.len())
                );
            }
            if d.name == "Earth" {
                let minimum = if size[1] > 1000 { 194 * 194 } else { 98 * 98 };
                assert!(draw.instances.iter().any(|i| i.texels.len() >= minimum));
                assert!(draw.instances.len() < 129);
            }
        }
    }
}

#[test]
fn foreground_detail_survives_a_full_scene_at_both_resolutions() {
    let scene = sample();
    for name in ["Ball · 40 mm", "Millimetre inlay"] {
        let dest = scene.destinations.iter().find(|d| d.name == name).unwrap();
        for size in [[960, 600], [1920, 1200]] {
            let draw = render::draw(&scene, &dest.view, size, false);
            let mesh = &draw.instances[0].mesh;
            assert!(
                mesh.vertices
                    .iter()
                    .any(|v| v.uv == [-1.; 2] && v.pos[2] < -1e5)
            );
            assert!(
                mesh.indices.iter().any(|&i| {
                    let [x, y, z] = mesh.vertices[i as usize].pos;
                    mesh.vertices[i as usize].uv == [0.; 2]
                        && x.hypot(y) < 0.03
                        && (0.6..=1.).contains(&-z)
                }),
                "{name} at {size:?}"
            );
        }
    }
}

#[test]
fn local_up_and_free_plane_are_independent_of_global_up() {
    let mut s = sample();
    let planet = s.nodes.iter().position(|n| n.atmosphere.is_some()).unwrap();
    let make = |name: &str, lon: f64| Node {
        name: name.into(),
        parent: planet,
        surface: Some([0., lon, 0.]),
        ..Node::default()
    };
    let a = s.nodes.len();
    s.nodes.extend([make("Near", 0.), make("Far", 180.)]);
    s.validate().unwrap();
    let refs = frames(&s, a);
    assert!((refs[a + 1].rot.rotate(V::Y) + V::Y).length() < 1e-12);
    let mut v = s.destinations[0].view.clone();
    v.node = a;
    v.distance = 2.;
    v.offset = [0., 1.7, -2.];
    v.angles = [0.; 3];
    for _ in 0..50 {
        navigation::translate(&s, &mut v, -V::Z, true);
    }
    let eye = navigation::eye(&v);
    assert!((eye.y - 1.7).abs() < 0.001);
    assert!(eye.z < -30.);
}

#[test]
fn zoom_stays_above_the_surface_and_placement_uses_the_selected_plane() {
    let mut s = sample();
    let mut v = s
        .destinations
        .iter()
        .find(|d| d.name == "Moon")
        .unwrap()
        .view
        .clone();
    for _ in 0..32 {
        navigation::zoom(&s, &mut v, 0.74);
    }
    let altitude = navigation::eye(&v).length() - s.nodes[v.node].size[0] * 0.5;
    assert!(altitude > 0. && altitude < 1000.);
    let i = s.nodes.len();
    s.nodes.push(Node {
        name: "Board".into(),
        parent: v.node,
        angles: [0., 0., 90.],
        ..Default::default()
    });
    v.selected = Some(i);
    v.offset = [0., 0.62, 0.42];
    v.distance = 2.;
    v.angles = [0., -90., 0.];
    let (index, p) = navigation::on_grid(&s, &v, -V::Z).unwrap();
    assert_eq!(index, i);
    assert!((p - V::new(0.6, 0., 0.4)).length() < 1e-9);
}

#[test]
fn workspace_controls_interrupt_navigation_and_save_a_new_destination() {
    use lince_content::{
        harness::{StageDouble, headless_content},
        rows::Role,
    };
    use lince_scene::{NewWorkspace, SceneOp, Workspace};
    use lince_wire::Lod;
    let fonts = lince_stage::text::font::ui_font_db().unwrap();
    let (content, block) = headless_content(fonts).unwrap();
    let mut d = StageDouble::new(content, block, [1280., 720.]);
    let mut scene = Scene::new();
    let pid = Pid::generate();
    let data = sample();
    let count = data.destinations.len();
    scene
        .apply(&SceneOp::AddWorkspace(Box::new(NewWorkspace {
            workspace: Workspace::new(pid, "Journey", 0),
            settings: vec![(
                KEY.into(),
                Value::Text(serde_json::to_string(&data).unwrap().into()),
            )],
        })))
        .unwrap();
    let mut feed =
        super::super::Feed::from_scene(&scene, pid, crate::commands::table(), Default::default());
    feed.placed(pid, 0, Default::default());
    let (_ext, adder) = crate::adding::Ext::new(None, 0, pid, None).unwrap();
    let components = lince_workspace::Workspace::install(d.w(), Default::default());
    let _ops = super::super::install(d.w(), &components, feed, adder);
    super::super::mark_spatial(d.w(), 0, true);
    let surfaces = d.w().ext::<Surfaces>().unwrap();
    assert!(surfaces.mounted.borrow().is_empty());
    d.send(lince_wire::UiEvent::ItemBlock {
        first: 100,
        count: 64,
    });
    d.pump();
    d.w().run_timers(lince_wire::now_ns() + 20_000_000);
    let surface = surfaces.mounted.borrow()[0].clone();
    assert!((100..164).contains(&surface.item));
    d.place(surface.item, [0., 0.], [1280., 720.], Lod::Live);
    d.w().build_item(surface.item);
    d.pump();
    d.attach();
    d.click(Role::Button, "Earth settings").unwrap();
    d.click(Role::Button, "Next").unwrap();
    assert!(surface.moving.get());
    d.click(Role::Button, "Earth settings").unwrap();
    d.click(Role::Button, "Stop").unwrap();
    assert!(!surface.moving.get());
    let frozen = surface.camera.borrow().clone();
    d.click(Role::Button, "Earth settings").unwrap();
    d.click(Role::Button, "Edit").unwrap();
    d.click(Role::Button, "Save destination").unwrap();
    let saved = Space::decode(&surface.raw.borrow()).unwrap();
    assert_eq!(saved.destinations.len(), count + 1);
    assert_eq!(saved.camera, data.camera);
    let active = surface.camera.borrow().clone();
    let visitor = preserve_view(d.w(), pid, Some(surface.raw.borrow().clone())).unwrap();
    assert_eq!(Space::decode(&visitor).unwrap().camera, Some(active));
    assert_eq!(saved.destinations.last().unwrap().view, frozen);
    let sh = d.w().ext::<Shared>().unwrap();
    surface.prefer(d.w(), |s| s.globe.fog = !saved.globe.fog);
    surface.edit(d.w(), |s| s.markers = !s.markers);
    assert_ne!(surface.data.borrow().globe.fog, saved.globe.fog);
    assert_eq!(
        Space::decode(&surface.raw.borrow()).unwrap().globe.fog,
        saved.globe.fog
    );
    d.click(Role::Button, "Earth settings").unwrap();
    d.click(Role::Button, "Edit").unwrap();
    let mut scene = saved.clone();
    scene.camera = Some(scene.destinations[18].view.clone());
    restore_test(&mut d, &sh, scene.clone());
    d.click(Role::Button, "+ 1").unwrap();
    assert_eq!(surface.data.borrow().records[0].quantity, 1);
    d.click(Role::Button, "− 1").unwrap();
    assert_eq!(surface.data.borrow().records[0].quantity, 0);
    scene.camera = Some(scene.destinations[19].view.clone());
    restore_test(&mut d, &sh, scene.clone());
    d.click(Role::Button, "Earth settings").unwrap();
    d.click(Role::Button, "Grids").unwrap();
    d.click(Role::Button, "○   Local metric").unwrap();
    d.click(Role::Button, "Earth settings").unwrap();
    d.click(Role::Button, "Edit").unwrap();
    d.click(Role::Button, "Add box").unwrap();
    let (item, node, bind_gen, _, _) = d.hit([640., 360.]).unwrap();
    assert_eq!(node.0, d.find(Role::Image, "Spatial workspace").unwrap());
    for phase in [lince_wire::ValuePhase::Begin, lince_wire::ValuePhase::End] {
        d.send(lince_wire::UiEvent::Value {
            item,
            node,
            bind_gen,
            phase,
            fraction: [0.5, 0.5],
        });
    }
    d.pump();
    assert_eq!(surface.data.borrow().nodes.len(), scene.nodes.len() + 1);
    assert_eq!(
        surface.data.borrow().nodes.last().unwrap().parent,
        scene.destinations[19].view.node
    );
    fn restore_test(d: &mut StageDouble, sh: &Shared, data: Space) {
        sh.feed.borrow_mut().workspaces[0].space =
            Some(serde_json::to_string(&data).unwrap().into());
        sync(d.w(), sh);
        d.pump();
    }
}

#[test]
fn earth_starts_at_stonehenge_and_refreshes_after_horizontal_travel() {
    let s = sample();
    let mut v = s.camera.clone().unwrap();
    assert_eq!(v.travel, Travel::Walk);
    let [lat, lon, h] = ground::Ground::at(&s, &v).unwrap().at;
    assert!((lat - 51.1789).abs() < 0.0001 && (lon + 1.8262).abs() < 0.0001);
    assert!((h - 1.68).abs() < 0.001);
    let a = earth::Plan::new(&s, &v, 1.6).unwrap();
    assert!(!a.patches.is_empty());
    let mut shape = s.globe.clone();
    shape
        .strokes
        .push(nucleus::canvas::declaration::space::Brush {
            profile: Default::default(),
            latitude: lat,
            longitude: lon,
            radius: 3.,
            height: -1.,
            city: None,
        });
    assert!(a.patches.iter().any(|p| {
        let [u, v] = p.grid(12, &a, &shape, &Default::default());
        u.iter()
            .any(|&x| (p.at(x, 0.).longitude - lon).abs() < 1e-8)
            && v.iter().any(|&y| (p.at(0., y).latitude - lat).abs() < 1e-8)
    }));
    v.offset[0] += 1400.;
    let b = earth::Plan::new(&s, &v, 1.6).unwrap();
    assert_ne!(a.patches, b.patches);
    let mut fog = s.clone();
    fog.globe.fog = true;
    assert_eq!(b.patches, earth::Plan::new(&fog, &v, 1.6).unwrap().patches);
}

#[test]
fn topology_and_geographic_brush_share_support_across_the_dateline() {
    use lince_world::terrain::{Effect, Field, Preset};
    use nucleus::canvas::declaration::space::Brush;
    let mut s = sample();
    let map = earth::Map::default();
    let field = Field {
        effects: vec![Effect::preset(Preset::Hill, [0., 0.], 250., [500., 500.])],
    };
    assert_eq!(map.height(&s, &field, 51.1789, -1.8262), 2.5);
    let mut mount = s.nodes.last().unwrap().clone();
    mount.surface = Some([10., 10., 0.]);
    s.nodes.push(mount);
    assert_eq!(map.height(&s, &field, 51.1789, -1.8262), 2.5);
    s.globe.city = true;
    s.globe.strokes.push(Brush {
        profile: Default::default(),
        latitude: 0.,
        longitude: -179.99999,
        radius: 10.,
        height: -2.,
        city: Some(false),
    });
    assert!(map.height(&s, &field, 0., 179.99999) < -1.);
    let c = lince_map::Coordinate {
        latitude: 0.,
        longitude: 179.99999,
    };
    assert!(!earth::painted(&s.globe, c));
    s.validate().unwrap();
    s.globe.strokes.clear();
    assert_eq!(map.height(&s, &field, 0., 179.99999), 0.);
    assert!(earth::painted(&s.globe, c));
}

#[test]
fn fresh_desktop_starts_facing_a_named_square_with_a_stable_link() {
    let mut scene = Scene::new();
    for op in initial().unwrap() {
        scene.apply(&op).unwrap();
    }
    let spaces = scene.workspaces_in_order();
    assert_eq!(spaces.len(), 2);
    assert_eq!(&*spaces[0].name, "Earth");
    assert_eq!(&*spaces[1].name, "Square");
    let square = spaces[1];
    assert_eq!(square.cameras.dim, lince_scene::Dim::Flat);
    let load = crate::spaces::Load::of(&scene, square.pid, Pid::NIL)
        .with_world(&scene, std::path::Path::new("/assets"));
    let clock = load.restored.iter().map(|n| &n.placement).find(|p| {
        matches!(&p.content, lince_scene::Content::Native { kind } if &**kind == crate::life::TIME_CASTLE)
    }).unwrap();
    let normal = lince_world::math::Quat::from_array(clock.orientation.unwrap())
        .rotate(lince_world::math::Vec3::Z);
    assert!(normal.y > 0.99);
    let slabs = &load.spatial.as_ref().unwrap().carriers;
    assert!(
        slabs.iter().any(|p| p.summary.title.as_ref() == "Floor"
            && p.pos.to_units()[2] == 0.
            && p.depth > 0.)
    );
    assert!(slabs.iter().any(|p| p.summary.title.as_ref() == "Ceiling"
        && p.pos.to_units()[2] - f64::from(p.depth) > clock.pos.to_units()[2]));
    assert!(
        slabs
            .iter()
            .any(|p| p.summary.title.as_ref() == "Gallery wall"
                && p.pos.to_units()[1] < clock.pos.to_units()[1])
    );
    let data = Space::decode(&source(&scene, spaces[0].pid).unwrap()).unwrap();
    assert!(data.diorama(data.destinations[21].view.node));
    assert!(!data.diorama(data.camera.as_ref().unwrap().node));
    let door = &data.globe.entrances[0];
    assert_eq!(door.target, spaces[1].pid.ulid());
    let v = data.camera.as_ref().unwrap();
    let plan = earth::Plan::new(&data, v, 1.7).unwrap();
    let site = plan
        .frame
        .compose(&plan.body.site([door.site[0], door.site[1], 0.]));
    let eye = site.inverse().trans;
    assert!(
        eye.z > 2.
            && eye.z < door.reveal
            && eye.x.abs() > door.width * 0.5
            && eye.x.abs() < eye.z * 0.7
            && eye.y < door.height
    );
    assert!(site.trans.z < 0.);
    assert!(spaces.iter().all(|ws| ws.pid != Pid::NIL));
}

#[test]
fn hosted_area_requires_confirmation_and_clears_on_workspace_change() {
    use lince_content::{
        harness::{StageDouble, headless_content},
        rows::Role,
        vocab::HostedArrival,
    };
    use lince_wire::UiEvent;
    let fonts = lince_stage::text::font::ui_font_db().unwrap();
    let (content, block) = headless_content(fonts).unwrap();
    let mut d = StageDouble::new(content, block, [1280., 720.]);
    controls::hosted_areas(d.w());
    d.send(UiEvent::ItemBlock {
        first: 300,
        count: 32,
    });
    d.send(UiEvent::WorkspaceActive {
        output: 0,
        workspace: 1,
    });
    let enter = |workspace| UiEvent::VisitWorkspace {
        workspace,
        target: HostedArrival {
            organ: "r_host".into(),
            target: "r_room".into(),
            position: [0.; 3],
        }
        .into(),
    };
    d.send(enter(2));
    d.pump();
    let baseline = d.w().items.len();
    d.send(enter(1));
    d.send(enter(1));
    d.pump();
    assert_eq!(d.w().items.len(), baseline + 1);
    let item = *d
        .w()
        .items
        .keys()
        .find(|&&id| (300..332).contains(&id))
        .unwrap();
    d.place(item, [0., 0.], [750., 620.], lince_wire::Lod::Live);
    d.pump();
    d.attach();
    assert!(d.find(Role::Button, "Join workspace").is_some());
    d.send(UiEvent::WorkspaceActive {
        output: 0,
        workspace: 2,
    });
    d.pump();
    assert!(!d.w().items.contains_key(&item));
}

#[test]
fn registered_survey_and_brush_use_one_support_with_soft_edges() {
    use nucleus::canvas::declaration::space::{Brush, BrushProfile, Survey};
    let mut s = sample();
    s.globe.relief = true;
    s.globe.surveys.push(Survey {
        source: "Survey fixture".into(),
        acquired: "2026".into(),
        licence: "test".into(),
        centre: [0., 0.],
        pitch_m: 2.,
        size: [5, 5],
        msl_m: std::sync::Arc::new(vec![50.; 25]),
    });
    let map = earth::Map::default();
    let m = 360. / lince_map::geometry::WORLD_METERS;
    let height = |s: &Space, x: f64| map.height(s, &Default::default(), 0., x * m);
    assert!((height(&s, 3.) - 25.).abs() < 0.001);
    assert_eq!(height(&s, 5.), 0.);
    s.globe.strokes.push(Brush {
        latitude: 0.,
        longitude: 0.,
        radius: 2.,
        height: -2.,
        city: None,
        profile: BrushProfile {
            aspect: 0.25,
            ..Default::default()
        },
    });
    assert_eq!(height(&s, 1.), 48.);
    s.globe.strokes[0].profile.heading_deg = 90.;
    assert_eq!(height(&s, 1.), 50.);
    s.validate().unwrap();
    s.globe.surveys[0].size[0] = 6;
    assert!(s.validate().is_err());
}

#[test]
fn an_oriented_passage_only_reserves_a_second_surface_locally() {
    use nucleus::canvas::declaration::space::{Brush, BrushProfile};
    let mut s = sample();
    s.globe.relief = false;
    let map = earth::Map::default();
    let field = Default::default();
    assert!(map.volumes(&s, &field).is_empty());
    let [latitude, longitude] = s.globe.floor_origin;
    s.globe.strokes.push(Brush {
        profile: BrushProfile {
            tunnel: true,
            heading_deg: 45.,
            aspect: 0.52,
            feather: 0.6,
        },
        latitude,
        longitude,
        radius: 16.,
        height: -4.,
        city: None,
    });
    s.validate().unwrap();
    let text = serde_json::to_string(&s).unwrap();
    let restored: Space = serde_json::from_str(&text).unwrap();
    let volume = map.volumes(&restored, &field)[0];
    assert!(volume.valid());
    assert_eq!(map.height(&restored, &field, latitude, longitude), -4.);
    assert_eq!(volume.support([0., 0., 168.]), Some(0.));
    assert_eq!(volume.support([0., 0., -232.]), None);
    assert_eq!(volume.support(volume.world([700., 0., 200.])), None);
    s.globe.strokes.clear();
    assert_eq!(map.height(&s, &field, latitude, longitude), 0.);
}

#[test]
fn the_active_and_secondary_camera_share_one_visible_request_set() {
    let s = sample();
    let view = &s.destinations.last().unwrap().view;
    let mut left = earth::Plan::new(&s, view, 1.5).unwrap();
    left.patches.truncate(2);
    let mut right = left.clone();
    right.patches[0].x += 5;
    right.clearance = 0.;
    let merged = earth::Plan::union(&[&left, &right]).unwrap();
    assert_eq!(
        merged.patches,
        [left.patches[0], right.patches[0], left.patches[1]]
    );
    assert_eq!(merged.clearance, 0.);
    assert!(earth::Plan::union(&[]).is_none());
}
