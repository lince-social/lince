use super::*;
use lince_content::{
    rows::{NodeIdx, NodeKind},
    style::{LayoutStyle, Sizing, Visual},
    vocab::{FileMode, FileScope},
    world::ShellEvent,
};
use lince_controls::look;
use std::cell::Cell;

#[derive(Clone, Copy)]
struct Panel {
    editor: Pid,
    data: Signal<Option<Arc<Data>>>,
    status: Status,
    room: Signal<Option<Pid>>,
    object: Signal<Option<Pid>>,
    effect: Signal<Option<Pid>>,
    light: Signal<Option<Pid>>,
    /// The models the mesh-copy scope edits: the last selection of models seen. A press on this
    /// Castle in normal mode clears the canvas selection, so it is kept here, and a new selection
    /// replaces it.
    models: Signal<Vec<Pid>>,
    review: Signal<Option<(Pid, Pid)>>,
}
impl Panel {
    fn send(self, w: &mut World, op: Op) {
        // Every request queues behind what is in flight: the worker takes them in order, so
        // nothing pressed while an answer is on its way is lost (an Undo after a commit, an Apply
        // after a Save). An edit carries the view it was made from; the worker judges it against
        // the scene as it is then, and refuses it when what it writes changed since that view.
        let Some(service) = w.ext::<Service>() else {
            return;
        };
        let job = Request {
            editor: self.editor,
            version: made_from(&op, w.peek(self.data).flatten().map(|d| d.version)),
            op,
            poster: w.poster(),
            data: self.data,
            status: self.status,
            seq: self.status.send(w),
        };
        if service.0.try_send(Job::Edit(job)).is_err() {
            self.status.say(w, "The scene worker is unavailable.");
        }
    }
    fn button(
        self,
        w: &mut World,
        parent: NodeIdx,
        label: &str,
        read: impl Fn(&World) -> Result<Op, String> + 'static,
    ) {
        look::button(w, parent, label, move |w| match read(w) {
            Ok(op) => self.send(w, op),
            Err(e) => self.status.say(w, e),
        });
    }
}

fn field(w: &mut World, parent: NodeIdx, label: &str, value: &str) -> NodeIdx {
    look::label(w, parent, look::SMALL, look::MUTED, label);
    look::input(
        w,
        parent,
        LayoutStyle::default().w(Sizing::Fill(1.)),
        label,
        value,
        4096,
    )
}
fn value(w: &World, n: NodeIdx) -> String {
    look::field_text(w, n)
}
fn num(w: &World, n: NodeIdx) -> Result<f64, String> {
    value(w, n)
        .parse::<f64>()
        .ok()
        .filter(|n| n.is_finite())
        .ok_or_else(|| "Enter a finite number.".into())
}
fn vector<const N: usize>(w: &World, n: NodeIdx) -> Result<[f64; N], String> {
    value(w, n)
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|s| !s.is_empty())
        .map(|part| {
            part.parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
                .ok_or_else(|| "Enter finite coordinates.".to_owned())
        })
        .collect::<Result<Vec<_>, String>>()?
        .try_into()
        .map_err(|_| format!("Enter {N} coordinates."))
}
fn numbers<T: ToString, const N: usize>(tuple: [T; N]) -> String {
    tuple.map(|n| n.to_string()).join(", ")
}
fn switch(w: &mut World, root: NodeIdx, label: &'static str, initial: bool) -> Signal<bool> {
    let sig = w.signal(initial);
    look::toggle(
        w,
        root,
        move |w| format!("{label} · {}", if w.get(sig) { "On" } else { "Off" }).into(),
        move |w| {
            let value = w.peek(sig).unwrap_or(false);
            w.set(sig, !value);
        },
    );
    sig
}
fn choose(
    w: &mut World,
    root: NodeIdx,
    label: &str,
    values: Vec<(Pid, String)>,
    selected: Signal<Option<Pid>>,
) {
    let labels: Vec<Arc<str>> = values.iter().map(|(_, n)| Arc::from(n.as_str())).collect();
    let ids: Vec<Pid> = values.into_iter().map(|(id, _)| id).collect();
    let resolve = ids.clone();
    lince_controls::dropdown::dropdown(
        w,
        root,
        lince_controls::dropdown::DropdownDef {
            name: label,
            placeholder: label,
        },
        move |_| labels.clone(),
        move |w| {
            let id = w.get(selected)?;
            resolve.iter().position(|v| *v == id)
        },
        move |w, idx| w.set(selected, ids.get(idx).copied()),
    );
}

pub(super) fn panel(w: &mut World, item: ItemId, parent: NodeIdx, pid: Pid) {
    let p = Panel {
        editor: pid,
        data: w.signal(None),
        status: Status::new(w),
        room: w.signal(None),
        object: w.signal(None),
        effect: w.signal(None),
        light: w.signal(None),
        models: w.signal(Vec::new()),
        review: w.signal(None),
    };
    // A refresh disposes the child controls. Only leaving the enclosing panel
    // or the explicit exit action may consume a completed review.
    let exit = Rc::new(Cell::new(None::<(Pid, Pid, u64)>));
    let live = exit.clone();
    w.effect(move |w| {
        live.set(None);
        let Some((item, generation)) = w.get(p.review) else {
            return;
        };
        if w.get(p.object) != Some(item) {
            w.set(p.review, None);
            return;
        }
        let Some(data) = w.get(p.data) else {
            return;
        };
        if data.selected.iter().any(|id| *id != item && *id != pid) {
            w.set(p.review, None);
            return;
        }
        if let Some(v) = data.derived.get(&item)
            && v.generation.as_deref() == Some(generation.ulid().as_str())
            && matches!(v.state, derived_density::State::Ready(_))
        {
            live.set(Some((item, generation, data.version)));
        }
    });
    w.on_cleanup(move |w| {
        // Signal storage is already gone on disposal. Queue the captured
        // operation directly and let the journal worker check it once more.
        let Some((item, generation, version)) = exit.take() else {
            return;
        };
        let Some(service) = w.ext::<Service>() else {
            return;
        };
        let request = Request {
            editor: pid,
            version: Some(version),
            op: Op::DerivedDensity(item, derived_density::Change::Exit(generation)),
            poster: w.poster(),
            data: p.data,
            status: p.status,
            seq: 0,
        };
        if service.0.try_send(Job::Edit(request)).is_err() {
            w.notices
                .push("The specimen draft remains available in Topology.".into());
        }
    });
    let body = w.node(
        parent,
        NodeKind::Scroll,
        LayoutStyle::column()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fill(1.))
            .pad(8.)
            .gap(4.)
            .scroll_y(),
        Visual {
            fill: look::PANEL,
            ..Visual::NONE
        },
    );
    look::label(w, body, look::TITLE, look::INK, "Topology");
    let row = look::row(w, body, 4.);
    look::button(w, row, "Refresh", move |w| p.send(w, Op::Read));
    // Undone through the worker, which shows the scene once the undo is in (as the old
    // interface's Topology did): a Refresh right after it can no longer read the scene before.
    look::button(w, row, "Undo scene edit", move |w| {
        p.send(w, Op::Undo(false))
    });
    look::button(w, row, "Redo", move |w| p.send(w, Op::Undo(true)));
    look::button(w, row, "Collect unused model variants", move |w| {
        p.send(w, Op::CollectVariants)
    });
    let pick = Rc::new(Cell::new(false));
    let pending = pick.clone();
    look::button(w, row, "Import 3D resource", move |w| {
        if !pending.replace(true) {
            w.pick_file(item, FileMode::Read, FileScope::File, false);
        }
    });
    w.on_shell(Rc::new(move |w, ev| match ev {
        ShellEvent::FileGranted { item: i, grants } if *i == item && pick.replace(false) => {
            if let Some(g) = grants.first() {
                let name = Arc::<str>::from(g.name.as_ref());
                let source = Arc::<str>::from(g.source.as_ref());
                if name.rsplit_once('.').is_some_and(|(_, ext)| {
                    matches!(ext.to_ascii_lowercase().as_str(), "gltf" | "glb" | "gcloud")
                }) {
                    crate::sands::place_model(w, &source, &name, None);
                } else {
                    p.status.say(w, "Choose a .gltf, .glb or .gcloud resource.");
                }
            }
        }
        ShellEvent::FileRefused { item: i, reason } if *i == item && pick.replace(false) => {
            p.status.say(w, reason.to_string())
        }
        // A new selection is read at once: a click on Refresh would clear it first.
        ShellEvent::Selection { items, .. } if !items.is_empty() => p.send(w, Op::Read),
        _ => (),
    }));
    look::status(w, body, "Topology edit", move |w| p.status.line(w));
    w.effect(move |w| {
        let Some(d) = w.get(p.data) else { return };
        if w.peek(p.object).flatten().is_none() {
            w.set(p.object, d.selected.iter().find(|id| **id != pid).copied());
        }
        let plane = field(
            w,
            body,
            "Creation height",
            &d.view.working_plane.to_string(),
        );
        let depth = field(
            w,
            body,
            "Selection depth",
            &d.view.selection_depth.to_string(),
        );
        p.button(w, body, "Apply view settings", move |w| {
            Ok(Op::View(num(w, plane)?, num(w, depth)?))
        });
        let objects: Vec<_> = d
            .objects
            .iter()
            .filter(|(id, _)| *id != pid)
            .map(|(id, title)| {
                (
                    *id,
                    if title.is_empty() {
                        id.to_string()
                    } else {
                        title.to_string()
                    },
                )
            })
            .collect();
        choose(w, body, "Choose object", objects, p.object);
        rooms(w, body, p, &d);
        doorway_controls(w, body, p, &d);
        material(w, body, p, &d);
        mesh_copies(w, body, p, &d);
        bulk_controls(w, body, p, &d);
        derived_property(w, body, p, &d);
        lights(w, body, p, &d);
        terrain(w, body, p, &d);
    });
    p.send(w, Op::Read);
}

fn rooms(w: &mut World, body: NodeIdx, p: Panel, d: &Data) {
    look::label(w, body, look::SECTION, look::INK, "Rooms");
    choose(
        w,
        body,
        "Choose room",
        d.rooms
            .iter()
            .map(|r| (r.pid, r.name.to_string()))
            .collect(),
        p.room,
    );
    let current = w.get(p.room);
    let room = d.rooms.iter().find(|r| Some(r.pid) == current);
    let name = field(w, body, "Room name", room.map_or("Room", |r| &*r.name));
    let at = field(
        w,
        body,
        "Room home position",
        &numbers(room.map_or([0.; 3], |r| r.home.to_units())),
    );
    let rot = field(
        w,
        body,
        "Home rotation (x, y, z, w)",
        &numbers(room.map_or(lince_scene::IDENTITY, |r| r.home_orient)),
    );
    let ambient = field(
        w,
        body,
        "Ambient red, green, blue, intensity",
        &numbers(room.map_or([1.; 4], |r| r.ambient)),
    );
    for (label, id) in [("Create room", None), ("Update room", current)] {
        if label == "Update room" && id.is_none() {
            continue;
        }
        p.button(w, body, label, move |w| {
            Ok(Op::Room {
                id,
                name: value(w, name),
                at: vector(w, at)?,
                rotation: vector(w, rot)?.map(|v| v as f32),
                ambient: vector(w, ambient)?.map(|v| v as f32),
            })
        });
    }
    let Some(room) = current else { return };
    let row = look::row(w, body, 4.);
    for (name, role) in [
        ("Add floor", RoomRole::Floor),
        ("Add wall", RoomRole::Wall),
        ("Add desk", RoomRole::Desk),
        ("Add computer", RoomRole::Computer),
    ] {
        p.button(w, row, name, move |_| Ok(Op::Proxy { room, role }));
    }
    for (name, room) in [
        ("Place object in room", Some(room)),
        ("Remove object from room", None),
    ] {
        p.button(w, body, name, move |w| {
            Ok(Op::Member {
                room,
                item: w.peek(p.object).flatten().ok_or("Choose an object.")?,
                role: RoomRole::Content,
            })
        });
    }
    let uid = field(w, body, "Record UID", "");
    let anchor = field(w, body, "Record anchor in room", "0, 0, 0");
    p.button(w, body, "Place Record card", move |w| {
        Ok(Op::Record {
            room,
            uid: value(w, uid),
            at: vector(w, anchor)?,
        })
    });
}

fn material(w: &mut World, body: NodeIdx, p: Panel, d: &Data) {
    let Some(item) = w.get(p.object) else { return };
    look::label(w, body, look::SECTION, look::INK, "Object material");
    let current = d
        .materials
        .iter()
        .find(|(id, _)| *id == item)
        .map(|(_, m)| m.clone())
        .unwrap_or_else(|| MaterialSpec::new(Pid::NIL, d.workspace));
    let colour = field(w, body, "Colour (RGBA, 0–1)", &numbers(current.colour));
    let texture = field(
        w,
        body,
        "Texture (plain, grain, tiles, brushed or asset ID)",
        match &current.texture {
            Texture::Plain => "plain",
            Texture::Grain => "grain",
            Texture::Tiles { .. } => "tiles",
            Texture::Brushed => "brushed",
            Texture::Asset(id) => id,
        },
    );
    let repeat = field(w, body, "Repeat", &current.repeat.to_string());
    let rough = field(w, body, "Roughness", &current.roughness.to_string());
    let metal = field(w, body, "Metallic", &current.metallic.to_string());
    let emit = field(w, body, "Emissive", &current.emissive.to_string());
    let lit = switch(w, body, "Lit", current.lit);
    let cast = switch(w, body, "Cast shadows", current.cast_shadows);
    let receive = switch(w, body, "Receive shadows", current.receive_shadows);
    p.button(w, body, "Apply material", move |w| {
        let mut spec = current.clone();
        spec.colour = vector(w, colour)?.map(|x| x as f32);
        spec.texture = match value(w, texture).as_str() {
            "plain" => Texture::Plain,
            "grain" => Texture::Grain,
            "tiles" => Texture::Tiles { grout: 0.05 },
            "brushed" => Texture::Brushed,
            id if is_asset_id(id) => Texture::Asset(id.into()),
            _ => return Err("Unknown texture.".into()),
        };
        spec.repeat = num(w, repeat)? as f32;
        spec.roughness = num(w, rough)? as f32;
        spec.metallic = num(w, metal)? as f32;
        spec.emissive = num(w, emit)? as f32;
        spec.lit = w.peek(lit).unwrap_or(false);
        spec.cast_shadows = w.peek(cast).unwrap_or(true);
        spec.receive_shadows = w.peek(receive).unwrap_or(true);
        Ok(Op::Material { item, spec })
    });
}

fn lights(w: &mut World, body: NodeIdx, p: Panel, d: &Data) {
    look::label(w, body, look::SECTION, look::INK, "Lights");
    choose(
        w,
        body,
        "Choose light",
        d.lights
            .iter()
            .map(|(id, _)| (*id, id.to_string()))
            .collect(),
        p.light,
    );
    let id = w.get(p.light);
    let spec = d
        .lights
        .iter()
        .find(|(i, _)| Some(*i) == id)
        .map(|(_, l)| l.clone())
        .unwrap_or_default();
    let kind = field(
        w,
        body,
        "Light kind",
        match spec.kind {
            LightKind::Point => "point",
            LightKind::Directional => "directional",
            LightKind::Spot { .. } => "spot",
        },
    );
    let pos = field(
        w,
        body,
        "Light position",
        &numbers(
            d.positions
                .get(&id.unwrap_or(Pid::NIL))
                .copied()
                .unwrap_or([0., 0., 120.]),
        ),
    );
    let direction = field(w, body, "Direction", &numbers(spec.dir));
    let colour = field(w, body, "Light RGB", &numbers(spec.colour));
    let intensity = field(w, body, "Intensity", &spec.intensity.to_string());
    let range = field(w, body, "Range", &spec.range.to_string());
    let shadow = field(
        w,
        body,
        "Shadow resolution (0, 256, 512, 1024)",
        &spec.shadow.unwrap_or(0).to_string(),
    );
    let enabled = switch(w, body, "Light enabled", spec.enabled);
    for (label, id) in [("Create light", None), ("Update light", id)] {
        if label == "Update light" && id.is_none() {
            continue;
        }
        p.button(w, body, label, move |w| {
            let kind = match value(w, kind).as_str() {
                "point" => LightKind::Point,
                "directional" => LightKind::Directional,
                "spot" => LightKind::Spot {
                    inner: 0.35,
                    outer: 0.7,
                },
                _ => return Err("Choose point, directional or spot.".into()),
            };
            let shadow = value(w, shadow)
                .parse::<u32>()
                .map_err(|_| "Enter a shadow resolution.")?;
            Ok(Op::Light {
                id,
                at: vector(w, pos)?,
                spec: LightSpec {
                    kind,
                    dir: vector(w, direction)?.map(|n| n as f32),
                    colour: vector(w, colour)?.map(|v| v as f32),
                    intensity: num(w, intensity)? as f32,
                    range: num(w, range)? as f32,
                    shadow: (shadow != 0).then_some(shadow),
                    enabled: w.peek(enabled).unwrap_or(true),
                },
            })
        });
    }
}

fn terrain(w: &mut World, body: NodeIdx, p: Panel, d: &Data) {
    look::label(w, body, look::SECTION, look::INK, "Floor editor");
    choose(
        w,
        body,
        "Choose terrain effect",
        d.terrain
            .iter()
            .map(|(id, t)| (*id, t.name.to_string()))
            .collect(),
        p.effect,
    );
    let id = w.get(p.effect);
    let t = d
        .terrain
        .iter()
        .find(|(i, _)| Some(*i) == id)
        .map(|(_, t)| t);
    let name = field(w, body, "Effect name", t.map_or("Hill", |t| &t.name));
    let preset = w.signal(t.map_or(Preset::Hill, |t| match &t.preset {
        TerrainPreset::Hill => Preset::Hill,
        TerrainPreset::Valley => Preset::Valley,
        TerrainPreset::Slope => Preset::Slope,
        TerrainPreset::Ring => Preset::Ring,
        TerrainPreset::Formula(_) => Preset::Formula,
    }));
    let row = look::row(w, body, 4.);
    for (label, option) in [
        ("Hill", Preset::Hill),
        ("Valley", Preset::Valley),
        ("Slope", Preset::Slope),
        ("Ring", Preset::Ring),
        ("Formula", Preset::Formula),
    ] {
        look::button(w, row, label, move |w| w.set(preset, option));
    }
    let center = d
        .positions
        .get(&id.unwrap_or(Pid::NIL))
        .copied()
        .unwrap_or([0.; 3]);
    let center = field(w, body, "Centre (x, y)", &numbers([center[0], center[1]]));
    let height = field(
        w,
        body,
        "Amplitude",
        &t.map_or(100., |t| t.amplitude).to_string(),
    );
    let extent = field(w, body, "Radii", &numbers(t.map_or([500.; 2], |t| t.radii)));
    let rotation = field(
        w,
        body,
        "Rotation (radians)",
        &t.map_or(0., |t| t.rotation).to_string(),
    );
    let falloff = field(w, body, "Falloff", &t.map_or(3., |t| t.falloff).to_string());
    let formula = field(
        w,
        body,
        "Formula",
        t.and_then(|t| match &t.preset {
            TerrainPreset::Formula(f) => Some(f.as_ref()),
            _ => None,
        })
        .unwrap_or("exp(-4*(x*x+y*y))"),
    );
    let enabled = switch(w, body, "Effect enabled", t.is_none_or(|t| t.enabled));
    let definition = move |w: &World| -> Result<TopologyEffect, String> {
        Ok(TopologyEffect {
            name: value(w, name),
            enabled: w.peek(enabled).unwrap_or(true),
            preset: w.peek(preset).unwrap_or_default(),
            amplitude: num(w, height)?,
            extent: vector(w, extent)?,
            rotation: num(w, rotation)?,
            falloff: num(w, falloff)?,
            formula: value(w, formula),
        })
    };
    look::button(w, body, "Preview heights", move |w| {
        let result = (|| -> Result<String, String> {
            let e = definition(w)?;
            let formula = e.compile()?;
            let hs = [-0.75, -0.5, 0., 0.5, 0.75]
                .into_iter()
                .map(|at| {
                    e.height(&formula, [at * e.extent[0], 0.])
                        .map(|v| format!("{v:.1}"))
                })
                .collect::<Result<Vec<_>, _>>()?;
            Ok(format!(
                "Cross-section at −¾, −½, centre, ½, ¾ radius · {}",
                hs.join(" · ")
            ))
        })();
        p.status.say(w, result.unwrap_or_else(|e| e));
    });
    for (label, id) in [
        ("Create terrain effect", None),
        ("Apply terrain changes", id),
    ] {
        if label == "Apply terrain changes" && id.is_none() {
            continue;
        }
        p.button(w, body, label, move |w| {
            Ok(Op::Terrain {
                id,
                effect: definition(w)?,
                center: vector(w, center)?,
            })
        });
    }
    if let Some(id) = id {
        p.button(w, body, "Remove terrain effect", move |_| {
            Ok(Op::DeleteTerrain(id))
        });
    }
}

fn doorway_controls(w: &mut World, parent: NodeIdx, p: Panel, data: &Data) {
    use lince_controls::slider::{SliderDef, slider};
    use nucleus::canvas::room::opening::Opening;
    let Some((wall, boundary)) = w
        .get(p.object)
        .and_then(|id| data.walls.get(&id).copied().map(|b| (id, b)))
    else {
        return;
    };
    let start = boundary.target;
    let left = w.signal(start.left);
    let right = w.signal(start.right);
    let lintel = w.signal(start.lintel);
    for (name, max, sig) in [
        ("Left jamb", boundary.width, left),
        ("Right jamb", boundary.width, right),
        ("Lintel height", boundary.height, lintel),
    ] {
        slider(w, parent, name, SliderDef::new(0., max, 0.1, 1, ""), sig);
    }
    look::status(w, parent, "Opening preview", move |w| {
        let target = Opening {
            left: w.get(left),
            right: w.get(right),
            lintel: w.get(lintel),
        };
        let Some(surface) = target.surface(boundary.width, boundary.height) else {
            return "The doorway must fit inside the wall.".into();
        };
        let points = surface.opening.map(|i| surface.points[i]);
        format!(
            "Opening · {:.1} wide × {:.1} high · jambs at {:.1} and {:.1}",
            points[2][0] - points[1][0],
            points[2][1],
            points[1][0],
            points[2][0]
        )
        .into()
    });
    let row = look::row(w, parent, 4.);
    look::button(w, row, "Cancel opening preview", move |w| {
        w.set(left, start.left);
        w.set(right, start.right);
        w.set(lintel, start.lintel);
    });
    p.button(w, row, "Commit wall opening", move |w| {
        let target = Opening {
            left: w.peek(left).ok_or("Closed preview")?,
            right: w.peek(right).ok_or("Closed preview")?,
            lintel: w.peek(lintel).ok_or("Closed preview")?,
        };
        target
            .surface(boundary.width, boundary.height)
            .ok_or("Opening does not fit the wall.")?;
        Ok(Op::Doorway { wall, target })
    });
}

fn mesh_copies(w: &mut World, parent: NodeIdx, p: Panel, d: &Data) {
    let editor = p.editor;
    let selected = d
        .selected
        .iter()
        .copied()
        .filter(|id| *id != editor)
        .collect::<Vec<_>>();
    let picked = if selected.is_empty() {
        w.peek(p.models)
            .unwrap_or_default()
            .into_iter()
            .filter(|id| d.model_sources.contains_key(id))
            .collect::<Vec<_>>()
    } else {
        selected
    };
    if picked.is_empty() || picked.iter().any(|id| !d.model_sources.contains_key(id)) {
        return;
    }
    if w.peek(p.models).as_ref() != Some(&picked) {
        w.set(p.models, picked.clone());
    }
    let sources: BTreeSet<_> = picked
        .iter()
        .filter_map(|id| d.model_sources.get(id))
        .collect();
    let shared = d
        .model_sources
        .iter()
        .filter(|(_, source)| sources.contains(source))
        .map(|(id, _)| *id)
        .collect::<Vec<_>>();
    let factor = field(w, parent, "Shape size in thousandths of source", "1000");
    let source_names = sources
        .into_iter()
        .map(|s| s.as_ref())
        .collect::<Vec<_>>()
        .join(", ");
    look::label(
        w,
        parent,
        look::SMALL,
        look::MUTED,
        &format!("Source {source_names}"),
    );
    // What the selected models show now: their sizes and how many packages they share, so a
    // resize can be read back (the source above stays the original's).
    let shown: Vec<&(Text, u32, Option<u32>)> = picked
        .iter()
        .filter_map(|id| d.model_shown.get(id))
        .collect();
    let sizes: BTreeSet<u32> = shown.iter().map(|(_, k, _)| *k).collect();
    let packages: BTreeSet<&Text> = shown.iter().map(|(p, _, _)| p).collect();
    look::label(
        w,
        parent,
        look::SMALL,
        look::MUTED,
        &format!(
            "Selected size {} thousandths · {} package{}",
            sizes
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(", "),
            packages.len(),
            if packages.len() == 1 { "" } else { "s" }
        ),
    );
    let colours: BTreeSet<_> = shown
        .iter()
        .map(|(_, _, c)| c.map_or_else(|| "source".to_owned(), |rgb| format!("#{rgb:06X}")))
        .collect();
    look::label(
        w,
        parent,
        look::SMALL,
        look::MUTED,
        &format!(
            "Vertex colours {}",
            colours.iter().cloned().collect::<Vec<_>>().join(", ")
        ),
    );
    let colour = field(
        w,
        parent,
        "Vertex RGB (#RRGGBB, blank for source)",
        if colours.len() == 1 {
            colours
                .first()
                .filter(|c| c.starts_with('#'))
                .map_or("", String::as_str)
        } else {
            ""
        },
    );
    for (scope, ids) in [
        ("Selected objects", picked),
        ("Edit shared definition", shared),
    ] {
        let label = format!("{scope} · {} models", ids.len());
        p.button(w, parent, &label, move |w| {
            let permille = value(w, factor)
                .parse::<u32>()
                .map_err(|_| "Enter an integer scale in thousandths.")?;
            let text = value(w, colour);
            let rgb = if text.is_empty() {
                None
            } else {
                let hex = text.strip_prefix('#').unwrap_or(&text);
                Some(
                    u32::from_str_radix(hex, 16)
                        .ok()
                        .filter(|_| hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
                        .ok_or("Use six hexadecimal digits for RGB.")?,
                )
            };
            Ok(Op::MeshCopies {
                rgb,
                targets: ids.clone(),
                permille,
            })
        });
    }
}

fn bulk_controls(w: &mut World, body: NodeIdx, p: Panel, d: &Data) {
    let Some(item) = w.get(p.object) else { return };
    look::label(w, body, look::SECTION, look::INK, "Physical material");
    let current = d.bulk.get(&item).cloned();
    if let Some(c) = &current {
        look::paragraph(
            w,
            body,
            look::BODY,
            look::INK,
            &c.summary().unwrap_or_else(|e| e),
        );
    }
    let row = look::wrap_row(w, body);
    for (label, wood) in [
        ("Assign measured steel", false),
        ("Assign measured wood", true),
    ] {
        p.button(w, row, label, move |_| {
            Ok(Op::Bulk(item, bulk_material::fixture(wood)))
        });
    }
    if let Some(original) = current {
        // The reading last compared stays in the fields, so it can be accepted as it was shown.
        let m = original.comparison.as_ref().unwrap_or(&original.chosen);
        let label = field(w, body, "Measurement source", &m.source);
        let condition = field(w, body, "Conditions", &m.conditions);
        let measured = field(
            w,
            body,
            "Mass g, σ g, volume cm³, σ cm³, correlation",
            &numbers([
                m.mass_g,
                m.sigma_g,
                m.volume_cm3,
                m.sigma_cm3,
                m.correlation,
            ]),
        );
        for (name, replace) in [
            ("Compare second measurement", false),
            ("Accept measurement", true),
        ] {
            let a = original.clone();
            p.button(w, body, name, move |w| {
                let mut a = a.clone();
                let mut other = a.chosen.clone();
                let [mass_g, sigma_g, volume_cm3, sigma_cm3, correlation] = vector(w, measured)?;
                other.source = value(w, label);
                other.conditions = value(w, condition);
                other.mass_g = mass_g;
                other.sigma_g = sigma_g;
                other.volume_cm3 = volume_cm3;
                other.sigma_cm3 = sigma_cm3;
                other.correlation = correlation;
                other.resolve()?;
                if replace {
                    a.chosen = other;
                    a.comparison = None;
                } else {
                    a.chosen.compare(&other)?;
                    a.comparison = Some(other)
                }
                Ok(Op::Bulk(item, a))
            });
        }
    }
}

fn derived_property(w: &mut World, body: NodeIdx, p: Panel, d: &Data) {
    use super::derived_density::{Change, State};
    let Some(item) = w.get(p.object) else { return };
    let v = d.derived.get(&item).cloned().unwrap_or_default();
    look::label(w, body, look::SECTION, look::INK, "Derived rod material");
    let title = d
        .objects
        .iter()
        .find(|(pid, _)| *pid == item)
        .map(|(_, t)| t.to_string())
        .unwrap_or_default();
    let active = d
        .effective_density
        .get(&item)
        .map(|v| v.summary())
        .unwrap_or_else(|| "No accepted material density".into());
    look::paragraph(
        w,
        body,
        look::BODY,
        look::INK,
        &format!("Affected occurrence: {title} ({item}) · {active}"),
    );
    let state = match &v.state {
        State::Pending => "Draft pending; accepted material retained".into(),
        State::Invalid(e) => format!("Invalid source: {e}"),
        State::Ready(c) => format!("Ready for review: {}", c.summary()),
        State::Applied(r) => format!("Applied source revision {r}"),
    };
    look::paragraph(w, body, look::BODY, look::INK, &state);
    let material = field(w, body, "Local material variant", &v.material);
    let conditions = field(w, body, "Applicability conditions", &v.conditions);
    let cell = field(w, body, "Cell a b c (Å) and angles (deg)", &v.cell);
    let site = field(w, body, "Crystal site", &v.site);
    let occ = field(w, body, "Site occupancy", &v.occupancy);
    let draft = move |w: &World| Change::Edit {
        site: value(w, site),
        occupancy: value(w, occ),
        cell: value(w, cell),
        material: value(w, material),
        conditions: value(w, conditions),
    };
    let initial = [
        v.site.clone(),
        v.occupancy.clone(),
        v.cell.clone(),
        v.material.clone(),
        v.conditions.clone(),
    ];
    w.effect(move |w| {
        for (field, expected) in [site, occ, cell, material, conditions]
            .into_iter()
            .zip(&initial)
        {
            if w.field_value(field)
                .is_some_and(|(s, _)| s.as_ref() != expected.as_str())
            {
                w.set(p.review, None);
                break;
            }
        }
    });
    look::button(w, body, "Save specimen draft", move |w| {
        w.set(p.review, None);
        let edit = draft(w);
        p.send(w, Op::DerivedDensity(item, edit));
    });
    look::button(w, body, "Recompute candidate", move |w| {
        let generation = Pid::generate();
        let edit = draft(w);
        w.set(p.review, Some((item, generation)));
        p.send(
            w,
            Op::DerivedDensity(
                item,
                Change::Review {
                    generation,
                    draft: Box::new(edit),
                },
            ),
        );
    });
    look::button(w, body, "Leave specimen editor", move |w| {
        let review = w.peek(p.review).flatten();
        w.set(p.review, None);
        if let Some((id, generation)) = review
            && id == item
            && v.generation.as_deref() == Some(generation.ulid().as_str())
            && matches!(v.state, State::Ready(_))
        {
            p.send(w, Op::DerivedDensity(item, Change::Exit(generation)));
        } else {
            p.status.say(
                w,
                "Material unchanged. Reopen the object to recover a saved draft.",
            );
        }
        w.set(p.object, None);
    });
    for (label, apply) in [
        ("Apply to selected occurrence", true),
        ("Discard specimen draft", false),
    ] {
        look::button(w, body, label, move |w| {
            w.set(p.review, None);
            p.send(
                w,
                Op::DerivedDensity(
                    item,
                    if apply {
                        Change::Adopt
                    } else {
                        Change::Discard
                    },
                ),
            );
        });
    }
    look::button(w, body, "Cancel automatic adoption", move |w| {
        w.set(p.review, None);
        p.status.say(
            w,
            "Material unchanged. The saved draft remains available for review.",
        );
    });
}
