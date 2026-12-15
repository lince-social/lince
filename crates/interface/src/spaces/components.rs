//! Saved placements and entry points for the space components.
use crate::adapter::rows::Interner;
use crate::{
    adding::{NewItem, new_placement},
    saving::Settings,
    store,
};
use lince_content::{reactive::RtExt, vocab::ItemId, world::World};
use lince_scene::{Content, Pid, SceneOp, Text, Value};
use lince_spaces::visibility::{
    Editor,
    model::{Data, Target},
};
use std::{
    rc::Rc,
    sync::{Arc, Mutex, PoisonError},
};

mod drawing;
mod freedoom;
pub(crate) mod simulation;
pub(crate) mod surface;
pub const DRAWING: &str = "spaces.drawing";
pub const DRAWING_ENTRY: store::Entry = store::Entry {
    kind: DRAWING,
    name: "Drawing Sand",
    description: "Draw, copy and export",
    size: [680., 610.],
    group: lince_workspace::model::StoreGroup::Sands,
};
pub const FREEDOOM: &str = "spaces.freedoom";
pub const FREEDOOM_ENTRY: store::Entry = store::Entry {
    kind: FREEDOOM,
    name: "Freedoom",
    description: "Play Freedoom locally with keyboard controls.",
    size: [520., 540.],
    group: lince_workspace::model::StoreGroup::Sands,
};
pub const SIMULATION: &str = "spaces.simulation";
pub const SIMULATION_ENTRY: store::Entry = store::Entry {
    kind: SIMULATION,
    name: "Simulation Castle",
    description: "Prepare a seed and events, run headless Cells, and inspect or replay the result.",
    size: [1000., 800.],
    group: lince_workspace::model::StoreGroup::Castles,
};
pub const MAP: &str = "spaces.map";
pub const MAP_ENTRY: store::Entry = store::Entry {
    kind: MAP,
    name: "Map",
    description: "Offline world overview, Record locations and downloadable detail.",
    size: [900., 680.],
    group: lince_workspace::model::StoreGroup::Castles,
};
pub const SHADER: &str = "spaces.shader";
pub const SHADER_ENTRY: store::Entry = store::Entry {
    kind: SHADER,
    name: "Shader Castle",
    description: "Edit and preview a Record's typed WGSL extension, rules and input mappings.",
    size: [920.0, 900.0],
    group: lince_workspace::model::StoreGroup::Castles,
};
pub const CONFIGURATION: &str = "spaces.configuration";
pub const CELL_ENTRY: store::Entry = store::Entry {
    kind: CONFIGURATION,
    name: "Configuration",
    description: "Cell identity, discovery, storage, and contacts.",
    size: [520.0, 540.0],
    group: lince_workspace::model::StoreGroup::Sands,
};
pub const VISIBILITY: &str = "spaces.visibility";
const SIZE: [f32; 2] = [520.0, 540.0];
pub const ENTRY: store::Entry = store::Entry {
    kind: VISIBILITY,
    name: "Visibility",
    description: "Compose Organ and proximity rules for Record data, saved places, and live locations.",
    size: SIZE,
    group: lince_workspace::model::StoreGroup::Sands,
};
pub const COMPONENTS: store::ComponentKinds = store::ComponentKinds {
    is_kind: |kind| {
        matches!(
            kind,
            crate::demeter::KIND
                | VISIBILITY
                | CONFIGURATION
                | SHADER
                | MAP
                | SIMULATION
                | FREEDOOM
                | DRAWING
                | surface::KIND
        )
    },
    is_default: |_| false,
    declare,
    forget: surface::forget,
    starting: |_| Vec::new(),
    seeded: "spaces.seeded",
    seed_ops: |pid, _| {
        vec![SceneOp::Setting {
            pid,
            key: Text::from("spaces.seeded"),
            value: Some(Value::Bool(true)),
        }]
    },
};

fn settings(target: &Target) -> Settings {
    vec![
        (
            Text::from("visibility.record"),
            Value::Text(Text::from(target.record_uid.as_str())),
        ),
        (
            Text::from("visibility.data"),
            Value::Text(Text::from(target.data.key())),
        ),
    ]
}

fn target(saved: &[(Text, Value)]) -> Target {
    let text = |key: &str| {
        saved.iter().find_map(|(k, v)| match v {
            Value::Text(t) if &**k == key => Some(&**t),
            _ => None,
        })
    };
    let uid = text("visibility.record")
        .filter(|u| nucleus::valid_uid(u, "r"))
        .unwrap_or("");
    let data = Data::ALL
        .iter()
        .map(|(d, _)| *d)
        .find(|d| Some(d.key()) == text("visibility.data"))
        .unwrap_or_default();
    Target {
        record_uid: uid.to_string(),
        data,
    }
}

fn declare(
    w: &mut World,
    item: ItemId,
    kind: &str,
    title: &str,
    saved: &[(Text, Value)],
    pid: Pid,
    ws: u8,
) -> bool {
    if kind == surface::KIND {
        let workspace = crate::workspace::pid_of_stage(w, ws);
        surface::declare(w, item, title, saved, workspace.unwrap_or(Pid::NIL));
        return true;
    }
    if kind == crate::demeter::KIND {
        crate::demeter::declare(w, item, title, saved, pid, ws);
        return true;
    }
    if kind == DRAWING {
        drawing::declare(w, item, title, saved, pid);
        return true;
    }
    if kind == FREEDOOM {
        freedoom::declare(w, item, title);
        return true;
    }
    if kind == SIMULATION {
        simulation::declare(w, item, title, saved, pid, ws);
        return true;
    }
    if kind == MAP {
        let restored = saved.iter().find_map(|(k, v)| match v {
            Value::Text(t) if &**k == "map.castle" => {
                serde_json::from_str::<lince_spaces::map::castle::Saved>(t).ok()
            }
            _ => None,
        });
        let mut state = restored.unwrap_or_default();
        state.records.retain(|u| nucleus::valid_uid(u, "r"));
        state.records.truncate(10_000);
        if !state.person.is_empty() && !nucleus::valid_uid(&state.person, "r") {
            state.person.clear();
        }
        if state
            .authority_node_id
            .as_ref()
            .is_some_and(|id| id.len() != 64 || !id.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            state.records.clear();
            state.authority_node_id = None;
        }
        let kept = w.kept_scope(item);
        let map = w.within(kept, |w| {
            lince_spaces::map::castle::Castle::new(
                w,
                item,
                state,
                ws,
                crate::boards::map_sources,
                map_reference,
            )
        });
        if let Some(pending) = w.ext::<MapRequests>() {
            let target = pending.0.borrow_mut().remove(&pid);
            if let Some((_, target)) = target.filter(|(at, _)| at.elapsed().as_secs() < 60) {
                match target {
                    MapRequest::Records(records) => map.target(w, records),
                    MapRequest::Public(points, deadline)
                        if deadline > std::time::Instant::now() =>
                    {
                        w.within(kept, |w| map.public_areas(w, points, deadline));
                    }
                    MapRequest::Public(..) => {}
                }
            }
        }
        w.add_item(item, title, map.builder());
        crate::saving::watch(
            w,
            item,
            pid,
            saved,
            Rc::new(move |w, _| vec![("map.castle".into(), Value::Text(map.snapshot(w).into()))]),
        );
        return true;
    }
    if kind == SHADER {
        let raw = saved
            .iter()
            .find_map(|(k, v)| match v {
                Value::Text(t) if &**k == "shader.castle" => Some(&**t),
                _ => None,
            })
            .unwrap_or("");
        let kept = w.kept_scope(item);
        let castle = w.within(kept, |w| {
            crate::adapter::spaces::shader::install_authoring(w);
            lince_spaces::shader::Castle::new(
                w,
                item,
                raw,
                lince_spaces::shader::Host {
                    preset: crate::adapter::spaces::shader::preset,
                    selected: crate::adapter::spaces::shader::selected_with_readings,
                    preview: crate::adapter::spaces::shader::preview,
                    embedded: crate::adapter::spaces::shader::embedded,
                    preferences: |w| {
                        w.ext::<store::Placing>().map_or((true, false), |placing| {
                            let settings = w.get(placing.workspace.model().settings);
                            (settings.shader_effects, settings.reduced_motion)
                        })
                    },
                    release: |w, owner| {
                        if let Some(effects) = w.ext::<crate::effects::Installed>() {
                            effects.castle_preview(w, owner, None);
                        }
                    },
                },
            )
        });
        w.add_item(item, title, castle.builder());
        crate::saving::watch(
            w,
            item,
            pid,
            saved,
            Rc::new(move |_, _| vec![("shader.castle".into(), Value::Text(castle.snapshot()))]),
        );
        return true;
    }
    if kind == CONFIGURATION {
        let kept = w.kept_scope(item);
        let panel = w.within(kept, |w| lince_spaces::configuration::Panel::new(w, item));
        w.add_item(item, title, panel.builder());
        return true;
    }
    if kind != VISIBILITY {
        return false;
    }
    let kept = w.kept_scope(item);
    let editor = w.within(kept, |w| {
        Editor::new(w, item, target(saved), crate::adapter::spaces::preview)
    });
    w.add_item(item, title, editor.builder());
    crate::saving::watch(
        w,
        item,
        pid,
        saved,
        Rc::new(move |_, _| settings(&editor.target())),
    );
    true
}

enum MapRequest {
    Records(lince_component_hosts::MapTarget),
    Public([(f64, f64, u32); 2], std::time::Instant),
}

#[derive(Default)]
struct MapRequests(
    std::cell::RefCell<std::collections::HashMap<Pid, (std::time::Instant, MapRequest)>>,
);

impl std::fmt::Debug for MapRequests {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Pending map placements")
    }
}

fn open_map(w: &mut World, request: MapRequest) {
    let Some(requests) = w.ext::<MapRequests>() else {
        return;
    };
    let placement = new_placement(
        Content::Native { kind: MAP.into() },
        [32., 32.],
        MAP_ENTRY.size,
        "Map",
    );
    let pid = placement.pid;
    let now = std::time::Instant::now();
    {
        let mut pending = requests.0.borrow_mut();
        pending.retain(|_, (at, _)| now.duration_since(*at).as_secs() < 60);
        if pending.len() >= 64 {
            return;
        }
        pending.insert(pid, (now, request));
    }
    if store::add(
        w,
        vec![NewItem {
            placement,
            area: None,
            settings: vec![],
        }],
    ) {
        w.after(60_000_000_000, move |_| {
            requests.0.borrow_mut().remove(&pid);
        });
    } else {
        requests.0.borrow_mut().remove(&pid);
    }
}
fn map_reference(reference: &str) -> Result<lince_component_hosts::MapTarget, String> {
    let invitation = nucleus::location::Invitation::parse(reference)?;
    Ok(lince_component_hosts::MapTarget {
        records: vec![invitation.record_uid],
        person: invitation
            .grant
            .as_ref()
            .map(|g| g.recipient.clone())
            .unwrap_or_default(),
        authority: Some(invitation.authority_node_id),
        invitation: invitation.grant.map(|_| reference.to_owned()),
    })
}
pub fn install(w: &mut World, uids: Arc<Mutex<Interner>>) {
    surface::install(w, uids.clone());
    drawing::install(w, uids.clone());
    simulation::install(w, uids.clone());
    w.set_ext(Rc::new(MapRequests::default()));
    w.set_ext(Rc::new(lince_component_hosts::OpenMap(Rc::new(
        |w, mut target| {
            if let Some(reference) = target.invitation.as_deref() {
                let Ok(mut parsed) = map_reference(reference) else {
                    return;
                };
                if parsed.person.is_empty() {
                    parsed.person = target.person;
                } else if !target.person.is_empty() && target.person != parsed.person {
                    return;
                }
                target = parsed;
            }
            open_map(w, MapRequest::Records(target));
        },
    ))));
    w.set_ext(Rc::new(lince_component_hosts::PublicMap(Rc::new(
        |w, mut points, expiry| {
            for (lat, lon, radius) in &mut points {
                if !(1000..=1_000_000).contains(&*radius) {
                    return;
                }
                let Ok(area) = nucleus::social::transport::Area::approximate(*lat, *lon, *radius)
                else {
                    return;
                };
                *lat = f64::from(area.latitude_e5) / 100_000.;
                *lon = f64::from(area.longitude_e5) / 100_000.;
            }
            let Ok(now) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) else {
                return;
            };
            let remaining = expiry
                .saturating_sub(now.as_secs() as i64)
                .min(nucleus::social::MAX_LIFETIME);
            if remaining > 0 {
                let deadline =
                    std::time::Instant::now() + std::time::Duration::from_secs(remaining as u64);
                open_map(w, MapRequest::Public(points, deadline));
            }
        },
    ))));
    w.set_ext(Rc::new(lince_component_hosts::MapSettings(Rc::new(
        lince_spaces::map::settings,
    ))));
    w.set_ext(Rc::new(lince_component_hosts::VisibilityControls(Rc::new(
        move |w, parent, record| {
            let uid = uids
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .uid(record)
                .cloned();
            let Some(uid) = uid else {
                return;
            };
            lince_spaces::visibility::record_controls(w, parent, uid.to_string(), |w, t| {
                let placement = new_placement(
                    Content::Native {
                        kind: Text::from(VISIBILITY),
                    },
                    [32.0, 32.0],
                    SIZE,
                    "Visibility",
                );
                store::add(
                    w,
                    vec![NewItem {
                        placement,
                        area: None,
                        settings: settings(&t),
                    }],
                );
            });
        },
    ))));
}
