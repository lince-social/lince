use std::sync::Arc;

use lince_content::reactive::RtExt;
use lince_content::store::ReceiptState;
use lince_content::vocab::ItemId;
use lince_content::world::World;
use lince_controls::theme::{Token, TokenOverrides, TokenValue};
use lince_records::actions::RecordAction;
use lince_sands::sand::{SandDef, TextArea};
use lince_scene::{
    Content, IDENTITY, Pid, PlacementValue, Room, RoomMember, RoomRole, SceneOp, Text, Value,
};
use lince_wire::screen::CameraOp;
use lince_workspace::areas::{Outline, Pull, Reach, Spec};

use crate::adding::{NewItem, Request, new_placement};

pub const NAME: &str = "showoff";

const NOTE: &str = "showoff\nA real, saved workspace. Edit this note, move it, tile it alongside Firefox, or add any Sand from the editor.\n\nTry Scale in Sand Store → Workspaces. Fly from the cosmic web to a 40 mm ball.";
const WORKBENCH: &str = "Model workbench\nEdit → Workspaces → Scene document\nTry the bracket example. Drag, undo and save. Open Accepted edits and measurements, or browse the example in Definition library.";
const BRACKET: &str = "Bracket\nDrag in Edit mode.";
pub(crate) const BRACKET_TITLE: &str = "Bracket";
const GRAVITY: &str = "Gravity\nRaise Y and release.";
const MESH: &str = "WGSL · generated, animated 3D geometry";
const PLAYGROUND: &str = "showoff · physics playground";
const SCULPTURE: &str = "Showoff sculpture";
const MESH_RECORD: &str = "Showoff · animated WGSL mesh";
const MESH_VERTICES: u32 = 32 * 20 * 6;
const MESH_DISPLACEMENT: f32 = 0.24;
const MESH_PROGRAM: &str = "showoff";
const MESH_SHADER: &str = "fn shade_mesh(point: MeshPoint, inputs: ShaderInputs) -> vec4<f32> { let bands = 0.5 + 0.5 * sin(point.local_position.y * 22.0 + inputs.time * f32(inputs.motion_allowed)); let color = mix(vec3<f32>(0.08, 0.55, 0.9), vec3<f32>(0.7, 0.25, 0.95), bands); let light = 0.35 + 0.65 * max(dot(normalize(point.normal), normalize(vec3<f32>(0.5, 0.8, 1.0))), 0.0); return vec4<f32>(color * light, 1.0); }";
pub(crate) const ROOM: &str = "Model workbench";
const GRAVITY_ELEVATION: f64 = 80.0;
const GRAVITY_DEPTH: f32 = 10.0;
const KIND: &str = "showoff-physics";
const KIND_TEXT: &str = "kind: showoff-physics";
const NO_ROOM: &str = "The Showoff workspace could not be made: no more workspaces can be kept.";

pub(crate) const MODEL: &[u8] = include_bytes!("../../fixtures/showoff.glb");

const AREA_AT: [f64; 2] = [620.0, 350.0];
const AREA_SIDE: f32 = 500.0;
const STRENGTH: f32 = 180.0;
const AREA_RGB: [u8; 3] = [80, 170, 210];
const AREA_OPACITY: f32 = 0.22;

const PEBBLES: [[f64; 2]; 3] = [[435.0, 270.0], [800.0, 300.0], [590.0, 475.0]];
const PEBBLE: [f32; 2] = [144.0, 96.0];
const PEBBLE_FILLS: [[u8; 4]; 3] = [
    [80, 120, 200, 255],
    [135, 80, 190, 255],
    [185, 125, 50, 255],
];
const PEBBLE_ROUNDNESS: f32 = 12.0;

const FRAME_MARGIN: f64 = 80.0;
const FRAME_MAX_ZOOM: f64 = 0.65;

fn component(kind: &str, at: [f64; 2], size: Option<[f32; 2]>) -> Option<NewItem> {
    let entry = crate::store::KINDS.iter().find(|e| e.kind == kind)?;
    Some(NewItem {
        placement: new_placement(
            Content::Native {
                kind: Text::from(entry.kind),
            },
            at,
            size.unwrap_or(entry.size),
            entry.name,
        ),
        area: None,
        settings: crate::store::starting_settings(entry.kind),
    })
}

fn card(area: TextArea, at: [f64; 2], size: [f32; 2]) -> NewItem {
    let kind = if area.editable {
        crate::sands::EDITABLE
    } else {
        crate::sands::TEXT
    };
    let def = SandDef {
        areas: vec![area],
        ..SandDef::default()
    };
    let title = def.areas[0].text.lines().next().unwrap_or("Note");
    NewItem {
        placement: new_placement(
            Content::Native {
                kind: Text::from(kind),
            },
            at,
            size,
            title,
        ),
        area: None,
        settings: crate::sands::sand_settings(&def),
    }
}

fn note(text: &str, editable: bool, at: [f64; 2], size: [f32; 2]) -> NewItem {
    card(TextArea::new(editable, text), at, size)
}

fn pebble(i: usize, uid: &str) -> NewItem {
    let mut n = note(&format!("Physics {}", i + 1), false, PEBBLES[i], PEBBLE);
    let mut own = TokenOverrides::default();
    own.set(Token::SandBackground, TokenValue::Color(PEBBLE_FILLS[i]));
    own.set(Token::Roundness, TokenValue::Number(PEBBLE_ROUNDNESS));
    if let Ok(json) = serde_json::to_string(&own) {
        n.settings.push((
            Text::from(crate::theme::ITEM_KEY),
            Value::Text(Text::from(json.as_str())),
        ));
    }
    n.settings.push((
        Text::from(crate::item_properties::KEY),
        Value::Text(Text::from(uid)),
    ));
    n
}

fn filter() -> String {
    serde_json::json!({ "source": "record", "where": [{ "any": [{ "text_contains": KIND }] }] })
        .to_string()
}

fn playground() -> NewItem {
    let mut spec = Spec::new(Outline::Circle);
    spec.name = Arc::from(PLAYGROUND);
    spec.reach = Reach::Shape(0.0);
    spec.pull = Some(Pull {
        repel: false,
        newtonian: false,
        strength: STRENGTH,
    });
    spec.filter = Arc::from(filter());
    let alpha = (AREA_OPACITY * 255.0).round() as u8;
    spec.background = Some([AREA_RGB[0], AREA_RGB[1], AREA_RGB[2], alpha]);
    let size = [AREA_SIDE, AREA_SIDE];
    let mut placement = new_placement(Content::Area, AREA_AT, size, PLAYGROUND);
    placement.summary.colour = 0;
    let record = crate::areas::record_of(placement.pid, &spec, size);
    NewItem {
        placement,
        area: Some(record),
        settings: crate::areas::settings_of(&spec),
    }
}

fn map() -> Option<NewItem> {
    let mut n = component(crate::spaces::components::MAP, [-1_520.0, 100.0], None)?;
    let saved = serde_json::json!({ "camera": { "center": { "latitude": -15.0, "longitude": -47.0 }, "zoom": 1.8 } });
    n.settings.retain(|(k, _)| &**k != "map.castle");
    n.settings.push((
        Text::from("map.castle"),
        Value::Text(Text::from(saved.to_string().as_str())),
    ));
    Some(n)
}

fn mesh_extension() -> nucleus::shader_effect::Extension {
    use nucleus::shader_effect::spatial::{
        DEFORM_SPHERE, Deformation, GENERATED_SPHERE, GeneratedGeometry, MeshSettings, Mode,
    };
    let effect = nucleus::shader_effect::Effect {
        mode: Mode::Mesh(MeshSettings {
            geometry: Some(GeneratedGeometry {
                source: GENERATED_SPHERE.into(),
                vertices: MESH_VERTICES,
            }),
            deformation: Some(Deformation {
                source: DEFORM_SPHERE.into(),
                max_displacement: MESH_DISPLACEMENT,
            }),
            ..MeshSettings::default()
        }),
        programs: std::collections::BTreeMap::from([(MESH_PROGRAM.into(), MESH_SHADER.into())]),
        rules: Vec::new(),
        fallback: MESH_PROGRAM.into(),
        ..nucleus::shader_effect::Effect::default()
    };
    nucleus::shader_effect::Extension::single(1, effect)
}

fn mesh_square(mesh: &str) -> NewItem {
    const SIZE: [f32; 2] = [400.0, 340.0];
    const CAPTION_SIZE: f32 = 14.0;
    const CAPTION_HEIGHT: f32 = 40.0;
    let caption = TextArea {
        rect: Some([0.0, 0.0, SIZE[0], CAPTION_HEIGHT]),
        text_size: Some(CAPTION_SIZE),
        ..TextArea::new(false, MESH)
    };
    let def = SandDef {
        areas: vec![caption],
        ..SandDef::default()
    };
    let mut n = NewItem {
        placement: new_placement(
            Content::Native {
                kind: Text::from(crate::sands::SQUARE),
            },
            [-230.0, -230.0],
            SIZE,
            MESH,
        ),
        area: None,
        settings: crate::sands::sand_settings(&def),
    };
    let appearance = lince_spaces::shader::surface::Appearance {
        record: mesh.to_owned(),
        ..Default::default()
    };
    if let Ok(json) = serde_json::to_string(&appearance) {
        n.settings.push((
            Text::from(crate::spaces::components::surface::KEY),
            Value::Text(Text::from(json.as_str())),
        ));
    }
    n
}

fn gravity() -> NewItem {
    let mut n = note(GRAVITY, false, [150.0, 220.0], [218.0, 120.0]);
    n.placement.pos.offset[2] = GRAVITY_ELEVATION;
    n.placement.depth = GRAVITY_DEPTH;
    n
}

fn bracket() -> NewItem {
    let mut n = note(BRACKET, false, [-240.0, 640.0], [238.0, 114.0]);
    n.settings.push((
        Text::from(crate::item_properties::KEY),
        Value::Text(Text::from(&*lince_records::create::identity())),
    ));
    n
}

pub fn items(uids: &[Arc<str>; 3], mesh: &str) -> Vec<NewItem> {
    let mut out = vec![playground()];
    out.push(note(NOTE, true, [-650.0, -150.0], [340.0, 260.0]));
    out.extend(component(
        crate::life::TIME_CASTLE,
        [640.0, -220.0],
        Some([360.0, 360.0]),
    ));
    out.push(mesh_square(mesh));
    out.extend(component(super::domains::KIND, [205.0, -180.0], None));
    out.extend(map());
    out.push(note(WORKBENCH, false, [-740.0, 440.0], [375.0, 248.0]));
    out.push(bracket());
    out.push(gravity());
    out.extend((0..3).map(|i| pebble(i, &uids[i])));
    out
}

fn workbench_room(workspace: Pid, items: &[NewItem]) -> Vec<SceneOp> {
    let find = |first: &str| {
        items
            .iter()
            .find(|n| &*n.placement.summary.title == first)
            .map(|n| &n.placement)
    };
    let (Some(bench), Some(bracket)) =
        (find(ROOM), find(BRACKET.lines().next().unwrap_or(BRACKET)))
    else {
        return Vec::new();
    };
    let room = Room {
        pid: bench.pid,
        workspace,
        name: Text::from(ROOM),
        home: bench.pos,
        home_orient: IDENTITY,
        ambient: [1.0; 4],
        parent: None,
    };
    vec![
        SceneOp::AddRoom {
            room: Box::new(room),
            settings: Vec::new(),
        },
        SceneOp::SetPlacement {
            pid: bracket.pid,
            value: PlacementValue::Room(Some(RoomMember {
                room: bench.pid,
                role: RoomRole::Content,
            })),
        },
    ]
}

fn bounds(items: &[NewItem]) -> [f64; 4] {
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for n in items {
        let (c, s) = (n.placement.pos.offset, n.placement.natural);
        for k in 0..2 {
            lo[k] = lo[k].min(c[k] - f64::from(s[k]) * 0.5);
            hi[k] = hi[k].max(c[k] + f64::from(s[k]) * 0.5);
        }
    }
    [lo[0], lo[1], hi[0] - lo[0], hi[1] - lo[1]]
}

fn tour() -> Result<Vec<NewItem>, String> {
    use nucleus::canvas::declaration::Definition;
    let def = Definition::parse(include_str!(
        "../../../../institute/workspaces/Showoff.sandbox/Workspace.lingua"
    ))?;
    let mut out = Vec::new();
    for item in def.layout.items {
        let at = [item.center[0], item.center[1] - 850.];
        let size = item.size.map(|x| x as f32);
        match item.kind.as_str() {
            "practice" => {
                let mut bench = component(super::practice::ENTRY.kind, at, Some(size))
                    .ok_or("Missing practice bench")?;
                for (name, value) in item.config {
                    let text = value.as_str().ok_or("Invalid tour setting")?;
                    bench
                        .settings
                        .push((format!("practice.{name}").into(), Value::Text(text.into())));
                }
                out.push(bench);
            }
            "text-sand" | "editable-sand" => {
                let area = item
                    .state
                    .get("areas")
                    .and_then(|a| a.get(0))
                    .ok_or("Missing tour card")?;
                let text = area["text"].as_str().ok_or("Missing tour text")?;
                let mut content = TextArea::new(item.kind == "editable-sand", text);
                content.text_size = area["size"].as_f64().map(|s| s as f32);
                content.wrap = area["wrap"].as_bool().unwrap_or(true);
                let mut entry = card(content, at, size);
                let tokens = crate::theme::overrides(&item.tokens)?;
                let json = serde_json::to_string(&tokens).map_err(|e| e.to_string())?;
                entry
                    .settings
                    .push((crate::theme::ITEM_KEY.into(), Value::Text(json.into())));
                out.push(entry);
            }
            _ => return Err("Unsupported tour item".into()),
        }
    }
    Ok(out)
}

pub fn open(w: &mut World) {
    open_to(w, false);
}

pub(super) fn open_domains(w: &mut World) {
    open_to(w, true);
}

fn open_to(w: &mut World, domains: bool) {
    if let Some((pid, _)) = crate::workspace::named(w)
        .into_iter()
        .find(|(_, name)| &**name == NAME)
    {
        crate::workspace::show(w, pid);
        if domains {
            focus_domains(w, pid);
        }
        return;
    }
    let made = crate::workspace::create(
        w,
        NAME,
        Box::new(move |w: &mut World, stage: Option<u8>| placed(w, stage, domains)),
    );
    if made.is_none() {
        w.notices.push(Arc::from(NO_ROOM));
    }
}

fn focus_domains(w: &mut World, workspace: Pid) {
    let Some(placing) = w.ext::<crate::store::Placing>() else {
        return;
    };
    let Some(adder) = placing.adder.clone() else {
        return;
    };
    let sands = placing.sands.borrow();
    let mut here = sands
        .iter()
        .filter(|s| crate::workspace::pid_of_stage(w, s.ws) == Some(workspace));
    if let Some(sand) = here.clone().find(|s| s.entry.kind == super::domains::KIND) {
        adder.show(workspace, Some(sand.item), Some(w.location.output));
        return;
    }
    let Some((owner, stage)) = here.next().map(|s| (s.item, s.ws)) else {
        w.notices.push(Arc::from(
            "Open the Showoff workspace before opening Domains.",
        ));
        return;
    };
    drop(sands);
    let Some(new) = component(super::domains::KIND, [0., 0.], None) else {
        return;
    };
    #[derive(Default)]
    struct AddingDomains(std::cell::Cell<bool>);
    let pending = w.ext::<AddingDomains>().unwrap_or_else(|| {
        let pending = std::rc::Rc::new(AddingDomains::default());
        w.set_ext(pending.clone());
        pending
    });
    if pending.0.replace(true) {
        return;
    }
    let focus = adder.clone();
    let output = w.location.output;
    let kept = new.clone();
    let sent = adder.add_from(
        Request {
            items: vec![new],
            groups: Vec::new(),
            world: Default::default(),
            poster: w.poster(),
            done: Box::new(move |w, _, ids| {
                if let Some(pending) = w.ext::<AddingDomains>() {
                    pending.0.set(false);
                }
                if let Some(item) = ids.first().copied().flatten() {
                    crate::store::declare_in(w, item, &kept, Some(stage));
                    focus.show(workspace, Some(item), Some(output));
                }
            }),
        },
        owner,
        workspace,
        true,
    );
    if !sent {
        pending.0.set(false);
    }
}

fn pebble_records(w: &mut World) -> [Arc<str>; 3] {
    let uids: [Arc<str>; 3] = std::array::from_fn(|_| lince_records::create::identity());
    for (i, uid) in uids.iter().enumerate() {
        let action = RecordAction::Create {
            identity: uid.clone(),
            head: Arc::from(format!("Physics {}", i + 1)),
            body: Arc::from(KIND_TEXT),
            slug: None,
            quantity: None,
            start: None,
            due: None,
            estimate: None,
            assertions: Vec::new(),
            assignees: Vec::new(),
            logs: Vec::new(),
        };
        w.action(None, &action.json());
    }
    uids
}

fn mesh_record(w: &mut World) -> Arc<str> {
    let uid = lince_records::create::identity();
    let action = RecordAction::Create {
        identity: uid.clone(),
        head: Arc::from(MESH_RECORD),
        body: Arc::from(""),
        slug: None,
        quantity: None,
        start: None,
        due: None,
        estimate: None,
        assertions: Vec::new(),
        assignees: Vec::new(),
        logs: Vec::new(),
    };
    let id = w.action(None, &action.json());
    w.on_receipt(id, move |w: &mut World, result: Result<(), Arc<str>>| {
        let made = match (result, w.untrack(|w| w.receipt(id))) {
            (
                Ok(()),
                Some(ReceiptState::Accepted {
                    created: Some(record),
                    ..
                }),
            ) => record,
            _ => {
                return w
                    .notices
                    .push(Arc::from("The Showoff's mesh Record could not be made."));
            }
        };
        if let Ok(body) = serde_json::to_string(&mesh_extension()) {
            w.run(
                None,
                Some(made),
                &format!("{}{body}", lince_spaces::shader::PUBLISH),
            );
        }
    });
    uid
}

fn placed(w: &mut World, stage: Option<u8>, domains: bool) {
    let shown = stage.and_then(|_| {
        crate::workspace::named(w)
            .into_iter()
            .find(|(_, name)| &**name == NAME)
    });
    let Some((pid, _)) = shown else {
        w.notices.push(Arc::from(NO_ROOM));
        return;
    };
    crate::workspace::show(w, pid);
    crate::workspace::set_physics(w, pid, true);
    let uids = pebble_records(w);
    let mesh = mesh_record(w);
    let mut items = items(&uids, &mesh);
    match tour() {
        Ok(cards) => items.extend(cards),
        Err(e) => w.notices.push(e.into()),
    }
    let frame = bounds(&items);
    let Some(adder) = w
        .ext::<crate::store::Placing>()
        .and_then(|p| p.adder.clone())
    else {
        return;
    };
    let kept = items.clone();
    let room = workbench_room(pid, &items);
    let saver = adder.clone();
    let sent = adder.send_at(
        Some([0.0, 0.0]),
        Request {
            items,
            groups: Vec::new(),
            world: Default::default(),
            poster: w.poster(),
            done: Box::new(move |w: &mut World, actual, ids: &[Option<ItemId>]| {
                for (n, id) in kept.iter().zip(ids) {
                    if let Some(item) = *id {
                        crate::store::declare_in(w, item, n, actual);
                    }
                }
                if ids.iter().all(Option::is_some) {
                    saver.save(room);
                }
                if let Some(item) = ids.iter().flatten().next() {
                    w.camera(
                        *item,
                        CameraOp::Frame {
                            rect: frame,
                            margin: FRAME_MARGIN,
                            max_zoom: FRAME_MAX_ZOOM,
                        },
                    );
                }
                crate::sands::place_model_bytes(w, MODEL, SCULPTURE, [-230.0, 400.0]);
                if domains {
                    focus_domains(w, pid);
                }
            }),
        },
    );
    if !sent {
        w.notices.push(Arc::from(
            "The Showoff workspace is empty: its Sands could not be placed.",
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn uids() -> [Arc<str>; 3] {
        std::array::from_fn(|_| lince_records::create::identity())
    }

    #[test]
    fn laboratory_includes_the_packaged_tour_and_both_cards() {
        let cards = tour().unwrap();
        assert_eq!(cards.len(), 3);
        assert!(cards.iter().any(|card| {
            card.settings.iter().any(|(name, value)| {
                &**name == "practice.lesson"
                    && matches!(value, Value::Text(text) if &**text == "Showoff")
            })
        }));
    }

    #[test]
    fn releasing_the_gravity_note_settles_only_its_slab_on_the_canvas() {
        use lince_dynamics::{
            BodyKind, BodySpec, Outbox, Pose, StaticShape, WorldCmd, WorldSettings,
        };

        let all = items(&uids(), "r_mesh");
        let row = all
            .iter()
            .position(|n| &*n.placement.summary.title == "Gravity")
            .unwrap() as u32;
        let note = &all[row as usize].placement;
        let start = crate::world3d::pose(note);
        let half = f64::from(crate::world3d::half_ext(note)[2]);
        assert_eq!((start.pos[2], half), (80., 5.));
        let mut world = lince_dynamics::World::new(
            1,
            WorldSettings {
                spatial: true,
                slab: half * 2.,
                gravity: [0., 0., -981.],
                ..Default::default()
            },
        );
        let mut out = Outbox::default();
        world.apply(
            WorldCmd::SetStatic {
                id: 1,
                shape: Some(Arc::new(StaticShape::Box {
                    centre: [0.; 3],
                    rot: Pose::IDENTITY_ROT,
                    half: [2_000., 2_000., half as f32],
                })),
            },
            &mut out,
        );
        for (index, item) in all.iter().enumerate() {
            let id = index as u32;
            let [width, height] = item.placement.natural.map(f64::from);
            let spec = BodySpec {
                pose: crate::world3d::pose(&item.placement),
                kind: if id == row {
                    BodyKind::Dynamic
                } else {
                    BodyKind::Pinned
                },
                ..BodySpec::card(0., 0., width, height)
            };
            world.apply(WorldCmd::AddBody { row: id, spec }, &mut out);
        }
        world.apply(WorldCmd::Hold { row, target: start }, &mut out);
        world.step(&mut out);
        assert_eq!(world.pose(row).unwrap(), start);
        world.apply(
            WorldCmd::Release {
                row,
                vel: Some([0.; 3]),
                cancel: false,
            },
            &mut out,
        );
        let mut fell = false;
        for _ in 0..600 {
            world.step(&mut out);
            let height = world.pose(row).unwrap().pos[2];
            fell |= (20.0..70.0).contains(&height);
            if world.at_rest() {
                break;
            }
        }
        assert!(fell && world.at_rest());
        assert_eq!(world.is_sleeping(row), Some(true));
        let z = world.pose(row).unwrap().pos[2];
        assert!((z - 10.).abs() < 0.5, "settled elevation {z}");
        for (index, item) in all.iter().enumerate() {
            if index as u32 != row {
                assert_eq!(
                    world.pose(index as u32).unwrap(),
                    crate::world3d::pose(&item.placement)
                );
            }
        }
    }

    #[test]
    fn the_showoff_places_the_old_items_where_the_old_did() {
        let all = items(&uids(), "r_mesh");
        assert_eq!(all.len(), 12);
        assert!(matches!(all[0].placement.content, Content::Area) && all[0].area.is_some());
        assert!(crate::areas::is_drawn(&all[0].settings));
        let at = |title: &str| {
            all.iter()
                .find(|n| &*n.placement.summary.title == title)
                .map(|n| (n.placement.pos.offset, n.placement.natural))
                .expect(title)
        };
        assert_eq!(at("showoff"), ([-650.0, -150.0, 0.0], [340.0, 260.0]));
        assert_eq!(at("Time Castle"), ([640.0, -220.0, 0.0], [360.0, 360.0]));
        assert_eq!(at(PLAYGROUND), ([620.0, 350.0, 0.0], [500.0, 500.0]));
        assert_eq!(at("Physics 2"), ([800.0, 300.0, 0.0], [144.0, 96.0]));
        assert_eq!(at("Map").1, [900.0, 680.0]);
        assert_eq!(bounds(&all), [-1_970.0, -400.0, 2_842.0, 1_097.0]);
        let gravity = all
            .iter()
            .find(|n| &*n.placement.summary.title == "Gravity")
            .expect("gravity");
        assert_eq!(
            (gravity.placement.pos.offset, gravity.placement.depth),
            ([150.0, 220.0, 80.0], 10.0)
        );
        let bracket = all
            .iter()
            .find(|n| &*n.placement.summary.title == "Bracket")
            .expect("bracket");
        assert!(
            bracket
                .settings
                .iter()
                .any(|(k, _)| &**k == crate::item_properties::KEY)
        );
        let ws = Pid(7);
        let bench = all
            .iter()
            .find(|n| &*n.placement.summary.title == ROOM)
            .expect("workbench")
            .placement
            .pid;
        match workbench_room(ws, &all).as_slice() {
            [
                SceneOp::AddRoom { room, .. },
                SceneOp::SetPlacement {
                    pid,
                    value: PlacementValue::Room(Some(m)),
                },
            ] => {
                assert_eq!(
                    (room.pid, room.workspace, &*room.name, room.home.offset),
                    (bench, ws, ROOM, [-740.0, 440.0, 0.0])
                );
                assert_eq!(
                    (*pid, m.room, m.role),
                    (bracket.placement.pid, bench, RoomRole::Content)
                );
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_square_shows_the_old_mesh_effect_of_its_record() {
        let all = items(&uids(), "r_mesh");
        let square = all
            .iter()
            .find(|n| n.placement.summary.title.starts_with("WGSL"))
            .expect("the Square");
        let saved = square
            .settings
            .iter()
            .find(|(k, _)| &**k == crate::spaces::components::surface::KEY)
            .map(|(_, v)| v.clone())
            .expect("its appearance");
        let Value::Text(t) = saved else {
            panic!("text")
        };
        let a: lince_spaces::shader::surface::Appearance =
            serde_json::from_str(&t).expect("an appearance");
        assert!(a.valid() && a.record == "r_mesh" && a.organ.is_empty());
        let Some((_, Value::Text(areas))) = square
            .settings
            .iter()
            .find(|(k, _)| &**k == crate::sands::key::AREAS)
        else {
            panic!("its areas")
        };
        let areas = lince_sands::sand::areas_from_json(areas);
        assert_eq!(
            (
                areas.len(),
                &*areas[0].text,
                areas[0].text_size,
                areas[0].rect.map(|r| [r[0], r[1]])
            ),
            (1, MESH, Some(14.0), Some([0.0, 0.0]))
        );
        let ext = mesh_extension();
        assert!(ext.bounded());
        let effect = ext.selected(None).expect("its effect");
        assert_eq!(
            effect.programs.get(MESH_PROGRAM).map(String::as_str),
            Some(MESH_SHADER)
        );
        effect
            .mode
            .validate()
            .expect("the mode passes the product's check");
        effect
            .mode
            .validate_program(MESH_SHADER)
            .expect("the program passes the product's check");
    }

    #[test]
    fn the_playground_attracts_the_pebbles_records_only() {
        let u = uids();
        let all = items(&u, "r_mesh");
        let spec = crate::areas::from_saved(
            PLAYGROUND,
            [500.0, 500.0],
            all[0].area.as_ref(),
            &all[0].settings,
        );
        assert_eq!(
            spec.pull,
            Some(Pull {
                repel: false,
                newtonian: false,
                strength: 180.0
            })
        );
        assert_eq!(spec.reach, Reach::Shape(0.0));
        assert_eq!(spec.background, Some([80, 170, 210, 56]));
        let _: protein::Protein =
            serde_json::from_str(&spec.filter).expect("the filter is a Protein");
        assert_eq!(
            lince_workspace::areas::view::readable_filter(&spec.filter),
            "Text contains showoff-physics"
        );
        for (i, uid) in u.iter().enumerate() {
            let p = all
                .iter()
                .find(|n| &*n.placement.summary.title == format!("Physics {}", i + 1))
                .expect("pebble");
            assert!(
                p.settings
                    .iter()
                    .any(|(k, v)| &**k == crate::item_properties::KEY
                        && *v == Value::Text(Text::from(&**uid)))
            );
            let own = p
                .settings
                .iter()
                .find(|(k, _)| &**k == crate::theme::ITEM_KEY)
                .and_then(|(_, v)| {
                    if let Value::Text(t) = v {
                        crate::theme::tokens_of(t)
                    } else {
                        None
                    }
                })
                .expect("its own look");
            assert_eq!(
                own.0.get(&Token::SandBackground),
                Some(&TokenValue::Color(PEBBLE_FILLS[i]))
            );
            assert_eq!(
                own.0.get(&Token::Roundness),
                Some(&TokenValue::Number(12.0))
            );
        }
    }
}
