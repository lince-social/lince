use super::*;
use lince_component_hosts::{
    ItemFacts, ItemPlacement, LightFacts, MaterialFacts, PlacementEdit, RoomAnchor, RoomFacts,
};
use lince_content::{
    jobs::Poster,
    reactive::{RtExt, Signal},
    vocab::ItemId,
    world::World,
};
use lince_scene::{
    Content, Group, NewPlacement, Placement, PlacementValue as P, Room, RoomMember, RoomRole,
    WorldPos, ZAt, spatial::*,
};
use std::rc::Rc;

pub(super) const MAX_TEXTURE_FILE: u64 = 8 * 1024 * 1024;
const MAX_TEXTURE_SIDE: u32 = 1024;

pub(crate) const DEFAULT_DEPTH: f64 = 10.;
const MAX_DEPTH: f64 = 100_000.;
const LIGHT_OFFSET: [f64; 3] = [0., 0., 120.];
const LIGHT_OWNER: &str = "3d.attached-light-owner";
fn default_light() -> LightSpec {
    LightSpec {
        range: 1_000.,
        intensity: 8_000.,
        ..LightSpec::default()
    }
}
fn default_material(ws: Pid) -> MaterialSpec {
    MaterialSpec {
        lit: true,
        ..MaterialSpec::new(Pid::NIL, ws)
    }
}

pub(crate) struct Request {
    item: ItemId,
    edit: Option<PlacementEdit>,
    poster: Poster,
    facts: Signal<Option<Arc<ItemFacts>>>,
    status: Signal<Arc<str>>,
}

pub(crate) fn install(w: &mut World, tx: tokio::sync::mpsc::Sender<super::topology::Job>) {
    let (facts, status) = (w.signal(None), w.signal(Arc::<str>::from("")));
    let send = Rc::new(
        move |w: &mut World, item: ItemId, edit: Option<PlacementEdit>| {
            let req = Request {
                item,
                edit,
                poster: w.poster(),
                facts,
                status,
            };
            if tx.try_send(super::topology::Job::Item(req)).is_err() {
                w.set(status, "The scene worker is unavailable.".into());
            }
        },
    );
    let (read, edit) = (send.clone(), send);
    w.set_ext(Rc::new(ItemPlacement {
        read: Rc::new(move |w, item| read(w, item, None)),
        edit: Rc::new(
            move |w: &mut World, item: ItemId, e: PlacementEdit| match e {
                PlacementEdit::ImportTexture { source, name } => {
                    import_texture(w, item, &source, &name, status, edit.clone())
                }
                e => edit(w, item, Some(e)),
            },
        ),
        facts,
        status,
    }));
    w.on_shell(Rc::new(
        |_: &mut World, ev: &lince_content::world::ShellEvent| {
            if let lince_content::world::ShellEvent::TextureFailed { id, why } = ev {
                texture_failed(id, why.clone());
            }
        },
    ));
}

static TEXTURE_FAILURES: std::sync::Mutex<Vec<(Arc<str>, Arc<str>)>> =
    std::sync::Mutex::new(Vec::new());
fn texture_failed(id: &str, why: Arc<str>) {
    if let Ok(mut f) = TEXTURE_FAILURES.lock() {
        f.retain(|(i, _)| &**i != id);
        f.push((id.into(), why));
    }
}
fn texture_failure(id: &str) -> Option<Arc<str>> {
    TEXTURE_FAILURES
        .lock()
        .ok()?
        .iter()
        .find(|(i, _)| &**i == id)
        .map(|(_, w)| w.clone())
}
fn forget_texture_failure(id: &str) {
    if let Ok(mut f) = TEXTURE_FAILURES.lock() {
        f.retain(|(i, _)| &**i != id);
    }
}

type EditFn = Rc<dyn Fn(&mut World, ItemId, Option<PlacementEdit>)>;

fn import_texture(
    w: &mut World,
    item: ItemId,
    source: &str,
    name: &str,
    status: Signal<Arc<str>>,
    then: EditFn,
) {
    let ext = name
        .rsplit_once('.')
        .map_or("", |(_, e)| e)
        .to_ascii_lowercase();
    if !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp") {
        w.set(status, "Choose a PNG, JPEG or WebP texture.".into());
        return;
    }
    let Some(assets) = crate::sands::assets(w) else {
        w.set(status, "Asset storage is unavailable.".into());
        return;
    };
    w.set(status, "Importing texture…".into());
    let (fetch, root) = (w.fetch(source, MAX_TEXTURE_FILE + 1), w.rt.root());
    let done = std::cell::Cell::new(false);
    w.within(root, |w| {
        w.effect(move |w| {
            if done.get() {
                return;
            }
            let Some(got) = w.fetched(fetch) else { return };
            done.set(true);
            let (assets, then) = (assets.clone(), then.clone());
            w.untrack(move |w| {
                w.cancel_fetch(fetch);
                match got {
                    Ok(bytes) => {
                        w.job(
                            move || package_texture(&assets, &bytes),
                            move |w, kept| match kept {
                                Ok(id) => then(w, item, Some(PlacementEdit::Texture(id.into()))),
                                Err(why) => w.set(status, why.into()),
                            },
                        );
                    }
                    Err(why) => w.set(status, why),
                }
            });
        });
    });
}

pub(crate) fn package_texture(assets: &std::path::Path, bytes: &[u8]) -> Result<String, String> {
    save_texture(assets,decode_texture(bytes)?)
}

pub(super) fn decode_texture(bytes:&[u8])->Result<image::RgbaImage,String>{
    if bytes.len() as u64 > MAX_TEXTURE_FILE {
        return Err("Texture files are limited to 8 MiB.".into());
    }
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    if !matches!(
        reader.format(),
        Some(image::ImageFormat::Png | image::ImageFormat::Jpeg | image::ImageFormat::WebP)
    ) {
        return Err("Choose a PNG, JPEG or WebP texture.".into());
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    let mut decoded = reader
        .decode()
        .map_err(|e| format!("The texture could not be read ({e})."))?;
    if decoded.width() > MAX_TEXTURE_SIDE || decoded.height() > MAX_TEXTURE_SIDE {
        decoded = decoded.thumbnail(MAX_TEXTURE_SIDE, MAX_TEXTURE_SIDE);
    }
    Ok(decoded.into_rgba8())
}

pub(super) fn save_texture(assets:&std::path::Path,pixels:image::RgbaImage)->Result<String,String>{
    let id = format!("{:032x}", Pid::generate().0);
    let dir = assets.join(&id);
    let written = std::fs::create_dir_all(&dir)
        .map_err(|e| e.to_string())
        .and_then(|()| {
            let part = dir.join("source.part");
            image::save_buffer_with_format(
                &part,
                pixels.as_raw(),
                pixels.width(),
                pixels.height(),
                image::ExtendedColorType::Rgba8,
                image::ImageFormat::Png,
            )
            .map_err(|e| e.to_string())?;
            std::fs::rename(&part, dir.join("source.png")).map_err(|e| e.to_string())
        });
    match written {
        Ok(()) => Ok(id),
        Err(e) => {
            let _ = std::fs::remove_dir_all(&dir);
            Err(format!("The texture could not be kept ({e})."))
        }
    }
}

fn texture_missing(s: &Scene, pid: Pid, assets: &std::path::Path) -> Option<&'static str> {
    let Texture::Asset(id) = &material_of(s, pid)?.texture else {
        return None;
    };
    let found = is_asset_id(id)
        && lince_world::records::asset_source(
            &assets.join(id.as_ref()),
            lince_world::records::AssetKind::Texture,
        )
        .is_some();
    (!found).then_some("Texture unavailable: its file is missing from this installation. Using plain material; import it again.")
}

pub(super) fn checked_ops(
    scene: &Scene,
    pid: Pid,
    edit: &PlacementEdit,
    assets: &std::path::Path,
) -> Result<Vec<SceneOp>, String> {
    match edit {
        PlacementEdit::Texture(id)
            if !(is_asset_id(id)
                && lince_world::records::asset_source(
                    &assets.join(id.as_ref()),
                    lince_world::records::AssetKind::Texture,
                )
                .is_some()) =>
        {
            return Err("Import the texture again: its file is missing.".into());
        }
        PlacementEdit::RetryTexture => {
            if let Some(why) = texture_missing(scene, pid, assets) {
                return Err(why.into());
            }
        }
        _ => (),
    }
    edit_ops(scene, pid, edit.clone())
}

pub(super) fn reload(scene: &Scene, pid: Pid, edit: &PlacementEdit) {
    match edit {
        PlacementEdit::Texture(id) => forget_texture_failure(id),
        PlacementEdit::RetryTexture => {
            if let Some(Texture::Asset(id)) = material_of(scene, pid).map(|m| &m.texture) {
                forget_texture_failure(id);
            }
        }
        _ => (),
    }
}

pub(super) fn handle(host: &mut Host, req: Request) {
    let result = (|| {
        let (tx, rx) = mpsc::channel();
        if !host.adder.pids(
            vec![req.item],
            Box::new(move |p| {
                let _ = tx.send(p);
            }),
        ) {
            return Err("The canvas is closed.".to_owned());
        }
        let pid = host
            .await_reply(rx)?
            .first()
            .copied()
            .flatten()
            .ok_or("This item is not saved.")?;
        let (_, version, scene) = host.read()?;
        if let Some(edit) = req.edit {
            let ops = checked_ops(&scene, pid, &edit, &host.assets)?;
            reload(&scene, pid, &edit);
            if !ops.is_empty() {
                host.commit_editor((nucleus::canvas::Editor::Material, scene.placements[&pid].workspace), version, ops, Vec::new(), &scene, Box::new(|| true))?;
                let (_, _, scene) = host.read()?;
                return facts(&scene, pid, req.item, &host.assets);
            }
        }
        facts(&scene, pid, req.item, &host.assets)
    })();
    req.poster.post(move |w| {
        if !w.rt.signal_alive(req.facts.id) {
            return;
        }
        match result {
            Ok(f) => {
                w.set(req.facts, Some(Arc::new(f)));
                w.set(req.status, "".into());
            }
            Err(e) => w.set(req.status, e.into()),
        }
    });
}

fn material_of(s: &Scene, pid: Pid) -> Option<&MaterialSpec> {
    match s.settings.get(&(pid, MATERIAL_KEY.into())) {
        Some(Value::Pid(m)) => s.materials.get(m),
        _ => None,
    }
}
fn managed(s: &Scene, p: &Placement) -> bool {
    snapshot::protected(s, p)
        || setting_value(s, p.pid, "backend.slot").is_some()
        || setting_value(s, p.pid, kanban::OWNER).is_some()
}

fn light_link(owner: Pid, group: Pid) -> Value {
    Value::List(Arc::from([Value::Pid(owner), Value::Pid(group)]))
}

fn light_of<'a>(s: &'a Scene, p: &Placement) -> Option<(&'a Placement, &'a LightSpec)> {
    let group = p.group?;
    let link = light_link(p.pid, group);
    let mut lights = s.placements.values().filter(|q| {
        q.group == Some(group)
            && matches!(q.content, Content::Light)
            && setting_value(s, q.pid, LIGHT_OWNER) == Some(&link)
    });
    let q = lights.next()?;
    if lights.next().is_some()
        || !s.groups.contains_key(&group)
        || q.pid == p.pid
        || q.workspace != p.workspace
        || q.pin.is_some()
        || q.room.map(|m| m.room) != p.room.map(|m| m.room)
        || q.room.is_some_and(|m| m.role != RoomRole::Content)
        || managed(s, q)
        || managed(s, p)
        || s.rooms.contains_key(&q.pid)
    {
        return None;
    }
    match s.spatial.get(&q.pid)? {
        Spatial::Light(light) => Some((q, light)),
        _ => None,
    }
}

pub(super) fn room_membership(
    s: &Scene,
    p: &Placement,
    member: Option<RoomMember>,
) -> Result<Vec<SceneOp>, String> {
    if managed(s, p)
        || setting_value(s, p.pid, LIGHT_OWNER).is_some()
        || p.pin.is_some()
        || s.rooms.contains_key(&p.pid)
        || member.is_some_and(|m| {
            s.rooms
                .get(&m.room)
                .is_none_or(|room| room.workspace != p.workspace)
                || setting(s, m.room, crate::practice::KEY).is_some()
        })
    {
        return Err("Choose an editable object and a room in this workspace.".into());
    }
    let mut ops = vec![SceneOp::SetPlacement {
        pid: p.pid,
        value: P::Room(member),
    }];
    let Some(group) = p.group else { return Ok(ops) };
    if p.room.map(|m| m.room) == member.map(|m| m.room) {
        return Ok(ops);
    }
    let mut others = s
        .placements
        .values()
        .filter(|q| q.pid != p.pid && q.group == Some(group));
    if s.groups.get(&group).is_none_or(|g| g.parent.is_some())
        || s.groups.values().any(|g| g.parent == Some(group))
    {
        return Err("Review the complete group before changing its room.".into());
    }
    if let Some(peer) = others.next() {
        if others.next().is_some() || light_of(s, p).is_none_or(|(light, _)| light.pid != peer.pid)
        {
            return Err("Change the room for the whole group or ungroup it first.".into());
        }
        ops.push(SceneOp::SetPlacement {
            pid: peer.pid,
            value: P::Room(member.map(|m| RoomMember {
                room: m.room,
                role: RoomRole::Content,
            })),
        });
    }
    Ok(ops)
}

fn drive_of(s: &Scene, light: Pid) -> LightDrive {
    LightDrive::of(setting_value(s, light, LIGHT_DRIVE_KEY))
}
fn setting_value<'a>(s: &'a Scene, pid: Pid, key: &str) -> Option<&'a Value> {
    s.settings.get(&(pid, lince_scene::Text::from(key)))
}

pub(super) fn facts(s: &Scene, pid: Pid, item: ItemId, assets: &std::path::Path) -> Result<ItemFacts, String> {
    let p = s.placements.get(&pid).ok_or("Placement closed.")?;
    let material = material_of(s, pid).map(|m| MaterialFacts {
        lit: m.lit,
        texture: match m.texture {
            Texture::Plain => "Plain",
            Texture::Grain => "Grain",
            Texture::Tiles { .. } => "Tiles",
            Texture::Brushed => "Brushed",
            Texture::Asset(_) => "Asset",
        }
        .into(),
        texture_status: texture_missing(s, pid, assets).map(Arc::from).or_else(|| {
            match &m.texture {
                Texture::Asset(id) => texture_failure(id),
                _ => None,
            }
        }),
        colour: m.colour,
        repeat: m.repeat,
        roughness: m.roughness,
        metallic: m.metallic,
        emissive: m.emissive,
        cast_shadows: m.cast_shadows,
        receive_shadows: m.receive_shadows,
    });
    let (at, lp) = (p.pos.to_units(), light_of(s, p));
    let light = lp.map(|(q, l)| {
        let o = q.pos.to_units();
        LightFacts {
            enabled: l.enabled,
            offset: [o[0] - at[0], o[1] - at[1], o[2] - at[2]],
            colour: l.colour,
            intensity: l.intensity,
            range: l.range,
            shadow: l.shadow,
            drive: drive_of(s, q.pid).name().into(),
        }
    });
    Ok(ItemFacts {
        item,
        depth: f64::from(p.depth),
        material,
        light,
        room: room_facts(s, p),
        room_choices: room_choices(s, p),
    })
}

fn suffix(pid: Pid) -> String {
    let h = format!("{:032x}", pid.0);
    h[h.len() - 6..].to_string()
}

fn room_choices(s: &Scene, p: &Placement) -> Vec<lince_component_hosts::RoomChoice> {
    use lince_component_hosts::RoomChoice;
    if s.rooms.contains_key(&p.pid) {
        return Vec::new();
    }
    let rooms: std::collections::HashMap<Pid, String> = s
        .rooms
        .values()
        .filter(|r| r.workspace == p.workspace)
        .map(|r| (r.pid, format!("{} · {}", r.name, suffix(r.pid))))
        .collect();
    let mut out: Vec<RoomChoice> = rooms
        .iter()
        .map(|(&pid, c)| RoomChoice {
            caption: c.as_str().into(),
            room: pid.0,
            anchor: None,
        })
        .collect();
    for q in s
        .placements
        .values()
        .filter(|q| q.pid != p.pid && q.workspace == p.workspace)
    {
        let Some(m) = q.room.filter(|m| m.role != RoomRole::Content) else {
            continue;
        };
        let Some(room) = rooms.get(&m.room) else {
            continue;
        };
        let title: String = q.summary.title.trim().chars().take(40).collect();
        let what = if title.is_empty() {
            suffix(q.pid)
        } else {
            title
        };
        out.push(RoomChoice {
            caption: format!("{room} / {} · {what}", role_name(m.role)).into(),
            room: m.room.0,
            anchor: Some(q.pid.0),
        });
    }
    out.sort_by(|a, b| a.caption.cmp(&b.caption));
    out
}

fn room_facts(s: &Scene, p: &Placement) -> Option<RoomFacts> {
    if let Some(r) = s.rooms.get(&p.pid) {
        return Some(RoomFacts::Room {
            name: Arc::from(&*r.name),
            ambient: r.ambient[3] > 0.,
        });
    }
    let m = p.room?;
    let r = s.rooms.get(&m.room)?;
    let (local, turn) = local_of(r, p);
    Some(RoomFacts::Member {
        name: Arc::from(&*r.name),
        role: role_name(m.role).into(),
        local,
        turn,
    })
}
fn role_name(r: RoomRole) -> &'static str {
    match r {
        RoomRole::Content => "Content",
        RoomRole::Floor => "Floor",
        RoomRole::Wall => "Wall",
        RoomRole::Desk => "Desk",
        RoomRole::Computer => "Computer",
    }
}
fn next_role(r: RoomRole) -> RoomRole {
    match r {
        RoomRole::Content => RoomRole::Floor,
        RoomRole::Floor => RoomRole::Wall,
        RoomRole::Wall => RoomRole::Desk,
        RoomRole::Desk => RoomRole::Computer,
        RoomRole::Computer => RoomRole::Content,
    }
}
fn home_of(r: &Room) -> (glam::DVec3, glam::DQuat) {
    (
        glam::DVec3::from_array(r.home.to_units()),
        glam::DQuat::from_array(r.home_orient.map(f64::from)).normalize(),
    )
}
fn orientation_of(p: &Placement) -> glam::DQuat {
    glam::DQuat::from_array(
        p.orientation
            .unwrap_or(lince_scene::IDENTITY)
            .map(f64::from),
    )
    .normalize()
}
fn local_of(r: &Room, p: &Placement) -> ([f64; 3], [f64; 3]) {
    let (home, orient) = home_of(r);
    let back = orient.inverse();
    let local = back * (glam::DVec3::from_array(p.pos.to_units()) - home);
    let (x, y, z) = (back * orientation_of(p)).to_euler(glam::EulerRot::XYZ);
    (
        local.to_array(),
        [x.to_degrees(), y.to_degrees(), z.to_degrees()],
    )
}
fn member_of<'a>(s: &'a Scene, p: &Placement) -> Result<(RoomMember, &'a Room), String> {
    let m = p.room.ok_or("Join a room first.")?;
    Ok((
        m,
        s.rooms
            .get(&m.room)
            .ok_or("The room is no longer available.")?,
    ))
}
fn room_ops(s: &Scene, r: Room, added: bool) -> Result<Vec<SceneOp>, String> {
    let meta = api::room::Room {
        name: r.name.to_string(),
        home: api::Pose {
            position: snapshot::axis(r.home.to_units()),
            rotation: snapshot::rotation(r.home_orient.map(f64::from)),
        },
        ambient_enabled: r.ambient[3] > 0.,
    };
    if !meta.valid() {
        return Err("Use a room name and a finite, normalized pose.".into());
    }
    let pid = r.pid;
    let mut m: api::Metadata = setting(s, pid, METADATA)
        .and_then(|t| serde_json::from_str(t).ok())
        .unwrap_or_default();
    m.room = Some(meta);
    let metadata = SceneOp::Setting {
        pid,
        key: METADATA.into(),
        value: Some(Value::Text(
            serde_json::to_string(&m).map_err(|e| e.to_string())?.into(),
        )),
    };
    let room = if added {
        SceneOp::AddRoom {
            room: Box::new(r),
            settings: Vec::new(),
        }
    } else {
        SceneOp::SetRoom(Box::new(r))
    };
    Ok(vec![room, metadata])
}

fn set_material(
    s: &Scene,
    pid: Pid,
    mut spec: MaterialSpec,
    ws: Pid,
) -> Result<Vec<SceneOp>, String> {
    spec.workspace = ws;
    if let Some(why) = spec.invalid() {
        return Err(why.into());
    }
    let current = s.settings.get(&(pid, MATERIAL_KEY.into())).and_then(|v| {
        if let Value::Pid(id) = v {
            Some(*id)
        } else {
            None
        }
    });
    spec.pid = current
        .filter(|id| {
            s.settings.iter().all(|((other, k), v)| {
                *other == pid || k.as_ref() != MATERIAL_KEY || v != &Value::Pid(*id)
            })
        })
        .unwrap_or_else(Pid::generate);
    let m = spec.pid;
    Ok(vec![
        SceneOp::SetMaterial(Box::new(spec)),
        SceneOp::Setting {
            pid,
            key: MATERIAL_KEY.into(),
            value: Some(Value::Pid(m)),
        },
    ])
}

fn edit_ops(s: &Scene, pid: Pid, edit: PlacementEdit) -> Result<Vec<SceneOp>, String> {
    let p = s.placements.get(&pid).ok_or("Placement closed.")?;
    let ws = p.workspace;
    let members: Vec<&Placement> = match p.group {
        Some(g) => s
            .placements
            .values()
            .filter(|q| q.group == Some(g) && q.pin.is_none())
            .collect(),
        None => vec![p],
    };
    let depth = |d: f64| -> Result<Vec<SceneOp>, String> {
        if !(d.is_finite() && (1.0..=MAX_DEPTH).contains(&d)) {
            return Err("Depth must be between 1 and 100000.".into());
        }
        Ok(vec![SceneOp::SetPlacement {
            pid,
            value: P::Depth(d as f32),
        }])
    };
    let material = material_of(s, pid).cloned();
    let edited = |f: &dyn Fn(&mut MaterialSpec)| {
        let mut m = material.clone().unwrap_or_else(|| default_material(ws));
        f(&mut m);
        set_material(s, pid, m, ws)
    };
    let light = light_of(s, p);
    let place = |at: glam::DVec3, orient: glam::DQuat| -> Result<Vec<SceneOp>, String> {
        if !at.is_finite() || !orient.is_finite() {
            return Err("Enter finite numeric values separated by commas.".into());
        }
        if members.iter().any(|q| q.workspace != ws || managed(s, q)) {
            return Err("Choose only editable members in this workspace.".into());
        }
        let (from, turn) = (
            glam::DVec3::from_array(p.pos.to_units()),
            (orient * orientation_of(p).inverse()).normalize(),
        );
        let mut ops = Vec::new();
        for q in members
            .iter()
            .filter(|q| q.pid != pid)
            .chain(std::iter::once(&p))
        {
            let to = at + turn * (glam::DVec3::from_array(q.pos.to_units()) - from);
            ops.push(SceneOp::SetPlacement {
                pid: q.pid,
                value: P::Pos(WorldPos::from_units(to.to_array())),
            });
            ops.push(SceneOp::SetPlacement {
                pid: q.pid,
                value: P::Orientation(Some(
                    (turn * orientation_of(q))
                        .normalize()
                        .to_array()
                        .map(|a| a as f32),
                )),
            });
        }
        Ok(ops)
    };
    let own_room = || {
        s.rooms
            .get(&pid)
            .filter(|r| r.workspace == ws)
            .ok_or_else(|| "Select a room.".to_owned())
    };
    let member = || member_of(s, p);
    let set_light = |spec: LightSpec| -> Result<Vec<SceneOp>, String> {
        if let Some(why) = spec.invalid() {
            return Err(why.into());
        }
        let (q, _) = light.ok_or("Enable the attached light first.")?;
        Ok(vec![SceneOp::SetSpatial {
            pid: q.pid,
            spatial: Some(Box::new(Spatial::Light(spec))),
        }])
    };
    match edit {
        PlacementEdit::Depth(d) => depth(d),
        PlacementEdit::DepthStep(by) => depth((f64::from(p.depth) + by).clamp(1., MAX_DEPTH)),
        PlacementEdit::DepthReset => depth(DEFAULT_DEPTH),
        PlacementEdit::Move(by) => {
            if !by.iter().all(|v| v.is_finite()) {
                return Err("Enter a finite move.".into());
            }
            Ok(members
                .iter()
                .map(|q| {
                    let a = q.pos.to_units();
                    SceneOp::SetPlacement {
                        pid: q.pid,
                        value: P::Pos(WorldPos::from_units([
                            a[0] + by[0],
                            a[1] + by[1],
                            a[2] + by[2],
                        ])),
                    }
                })
                .collect())
        }
        PlacementEdit::Rotate(axis, angle) => {
            let axis = [glam::DVec3::X, glam::DVec3::Y, glam::DVec3::Z]
                .get(axis)
                .copied()
                .ok_or("Choose an axis.")?;
            let turn = glam::DQuat::from_axis_angle(axis, angle);
            let middle = members
                .iter()
                .map(|q| glam::DVec3::from_array(q.pos.to_units()))
                .sum::<glam::DVec3>()
                / members.len().max(1) as f64;
            let mut ops = Vec::new();
            for q in &members {
                let at = middle + turn * (glam::DVec3::from_array(q.pos.to_units()) - middle);
                let orient = (turn
                    * glam::DQuat::from_array(
                        q.orientation
                            .unwrap_or(lince_scene::IDENTITY)
                            .map(f64::from),
                    ))
                .normalize();
                if members.len() > 1 {
                    ops.push(SceneOp::SetPlacement {
                        pid: q.pid,
                        value: P::Pos(WorldPos::from_units(at.to_array())),
                    });
                }
                ops.push(SceneOp::SetPlacement {
                    pid: q.pid,
                    value: P::Orientation(Some(orient.to_array().map(|a| a as f32))),
                });
            }
            Ok(ops)
        }
        PlacementEdit::EnableMaterial | PlacementEdit::ResetMaterial => {
            set_material(s, pid, default_material(ws), ws)
        }
        PlacementEdit::DisableMaterial => {
            let Some(m) = material else {
                return Ok(Vec::new());
            };
            let mut ops = vec![SceneOp::Setting {
                pid,
                key: MATERIAL_KEY.into(),
                value: None,
            }];
            if s.settings.iter().all(|((other, k), v)| {
                *other == pid || k.as_ref() != MATERIAL_KEY || v != &Value::Pid(m.pid)
            }) {
                ops.push(SceneOp::RemoveMaterial(m.pid));
            }
            Ok(ops)
        }
        PlacementEdit::ToggleLit => edited(&|m| m.lit = !m.lit),
        PlacementEdit::NextTexture => edited(&|m| {
            m.texture = match m.texture {
                Texture::Plain => Texture::Grain,
                Texture::Grain => Texture::Tiles { grout: 0.05 },
                Texture::Tiles { .. } => Texture::Brushed,
                _ => Texture::Plain,
            }
        }),
        PlacementEdit::ToggleCast => edited(&|m| m.cast_shadows = !m.cast_shadows),
        PlacementEdit::ToggleReceive => edited(&|m| m.receive_shadows = !m.receive_shadows),
        PlacementEdit::EnableLight => {
            if managed(s, p) || matches!(p.content, Content::Light) {
                return Err("Choose an editable owner for the light.".into());
            }
            if let Some((_, l)) = light {
                return set_light(LightSpec {
                    enabled: true,
                    ..l.clone()
                });
            }
            if p.group.is_some()
                && s.placements
                    .values()
                    .any(|q| q.group == p.group && matches!(q.content, Content::Light))
            {
                return Err("Choose the owner of the existing light.".into());
            }
            let (light, a) = (Pid::generate(), p.pos.to_units());
            let mut q = Placement::new(
                light,
                ws,
                Content::Light,
                WorldPos::from_units([
                    a[0] + LIGHT_OFFSET[0],
                    a[1] + LIGHT_OFFSET[1],
                    a[2] + LIGHT_OFFSET[2],
                ]),
                [36., 36.],
            );
            q.summary.title = "Light".into();
            let mut ops = Vec::new();
            let group = match p.group {
                Some(g) => g,
                None => {
                    let g = Pid::generate();
                    ops.push(SceneOp::AddGroup {
                        group: Box::new(Group {
                            pid: g,
                            parent: None,
                            name: None,
                            orientation: None,
                        }),
                        settings: Vec::new(),
                    });
                    ops.push(SceneOp::SetPlacement {
                        pid,
                        value: P::Group(Some(g)),
                    });
                    g
                }
            };
            q.room = p.room.map(|m| RoomMember {
                room: m.room,
                role: RoomRole::Content,
            });
            let mut settings = vec![(LIGHT_OWNER.into(), light_link(pid, group))];
            if p.room.is_some()
                && let Some(raw) = setting(s, pid, METADATA)
                && let Some(mut member) = serde_json::from_str::<api::Metadata>(raw)
                    .map_err(|e| e.to_string())?
                    .room_member
                    .filter(|m| m.parent.is_some())
            {
                member.role = api::room::Role::Content;
                let meta = api::Metadata {
                    room_member: Some(member),
                    ..Default::default()
                };
                settings.push((
                    METADATA.into(),
                    Value::Text(
                        serde_json::to_string(&meta)
                            .map_err(|e| e.to_string())?
                            .into(),
                    ),
                ));
            }
            ops.push(SceneOp::AddPlacement(Box::new(NewPlacement {
                placement: q,
                area: None,
                settings,
                at: ZAt::Top,
            })));
            ops.push(SceneOp::SetSpatial {
                pid: light,
                spatial: Some(Box::new(Spatial::Light(default_light()))),
            });
            ops.push(SceneOp::SetPlacement {
                pid: light,
                value: P::Group(Some(group)),
            });
            Ok(ops)
        }
        PlacementEdit::DisableLight => match light {
            Some((_, l)) => set_light(LightSpec {
                enabled: false,
                ..l.clone()
            }),
            None => Ok(Vec::new()),
        },
        PlacementEdit::ResetLight => {
            let (q, _) = light.ok_or("Enable the attached light first.")?;
            let a = p.pos.to_units();
            let mut ops = set_light(default_light())?;
            ops.push(SceneOp::SetPlacement {
                pid: q.pid,
                value: P::Pos(WorldPos::from_units([
                    a[0] + LIGHT_OFFSET[0],
                    a[1] + LIGHT_OFFSET[1],
                    a[2] + LIGHT_OFFSET[2],
                ])),
            });
            Ok(ops)
        }
        PlacementEdit::NextShadow => {
            let (_, l) = light.ok_or("Enable the attached light first.")?;
            set_light(LightSpec {
                shadow: match l.shadow {
                    None => Some(256),
                    Some(256) => Some(512),
                    Some(512) => Some(1024),
                    _ => None,
                },
                ..l.clone()
            })
        }
        PlacementEdit::NextLightDrive => {
            let (q, _) = light.ok_or("Enable the attached light first.")?;
            Ok(vec![SceneOp::Setting {
                pid: q.pid,
                key: LIGHT_DRIVE_KEY.into(),
                value: drive_of(s, q.pid).next().value(),
            }])
        }
        PlacementEdit::Texture(id) => {
            if !is_asset_id(&id) {
                return Err("A texture names an asset by its 32 hex digits.".into());
            }
            edited(&|m| m.texture = Texture::Asset(id.clone()))
        }
        PlacementEdit::RetryTexture => {
            let m = material
                .clone()
                .filter(|m| matches!(m.texture, Texture::Asset(_)))
                .ok_or("This material has no local texture.")?;
            set_material(s, pid, m, ws)
        }
        PlacementEdit::ImportTexture { .. } => {
            Err("Choose the texture with Browse texture… first.".into())
        }
        PlacementEdit::Fields(f) => {
            let limits = "Settings exceed the limits shown beside the fields; nothing was applied.";
            let mut ops = Vec::new();
            if let Some(m) = material.clone() {
                let m = MaterialSpec {
                    colour: f.colour,
                    repeat: f.repeat,
                    roughness: f.roughness,
                    metallic: f.metallic,
                    emissive: f.emissive,
                    ..m
                };
                if m.invalid().is_some() {
                    return Err(limits.into());
                }
                ops.extend(set_material(s, pid, m, ws)?);
            }
            if let Some((q, l)) = light {
                let spec = LightSpec {
                    colour: f.light_colour,
                    intensity: f.light_intensity,
                    range: f.light_range,
                    ..l.clone()
                };
                if spec.invalid().is_some()
                    || !f
                        .light_offset
                        .iter()
                        .all(|v| v.is_finite() && v.abs() <= MAX_DEPTH)
                {
                    return Err(limits.into());
                }
                let a = p.pos.to_units();
                ops.push(SceneOp::SetSpatial {
                    pid: q.pid,
                    spatial: Some(Box::new(Spatial::Light(spec))),
                });
                ops.push(SceneOp::SetPlacement {
                    pid: q.pid,
                    value: P::Pos(WorldPos::from_units([
                        a[0] + f.light_offset[0],
                        a[1] + f.light_offset[1],
                        a[2] + f.light_offset[2],
                    ])),
                });
            }
            Ok(ops)
        }
        PlacementEdit::MakeRoom => {
            if s.rooms.contains_key(&pid) {
                return Err("This item is already a room.".into());
            }
            if p.room.is_some() {
                return Err("Detach this item from its room first.".into());
            }
            if p.pin.is_some() {
                return Err(
                    "Room placements use world coordinates and cannot be pinned to the screen."
                        .into(),
                );
            }
            let name = if p.summary.title.is_empty() {
                "Room".into()
            } else {
                p.summary.title.clone()
            };
            room_ops(
                s,
                Room {
                    pid,
                    workspace: ws,
                    name,
                    home: p.pos,
                    home_orient: p.orientation.unwrap_or(lince_scene::IDENTITY),
                    ambient: [1.; 4],
                    parent: None,
                },
                true,
            )
        }
        PlacementEdit::RoomName(name) => {
            let name = name.trim();
            if name.is_empty() {
                return Err("Enter a room name.".into());
            }
            room_ops(
                s,
                Room {
                    name: name.into(),
                    ..own_room()?.clone()
                },
                false,
            )
        }
        PlacementEdit::RoomAnchor(a) => {
            own_room()?;
            let role = match a {
                RoomAnchor::Floor => RoomRole::Floor,
                RoomAnchor::Wall => RoomRole::Wall,
                RoomAnchor::Desk => RoomRole::Desk,
                RoomAnchor::Computer => RoomRole::Computer,
            };
            super::topology::edit(s, ws, super::topology::Op::Proxy { room: pid, role })
        }
        PlacementEdit::ResetRoom => {
            let r = own_room()?;
            Ok(vec![
                SceneOp::SetPlacement {
                    pid,
                    value: P::Pos(r.home),
                },
                SceneOp::SetPlacement {
                    pid,
                    value: P::Orientation(Some(r.home_orient)),
                },
            ])
        }
        PlacementEdit::ToggleAmbient => {
            let r = own_room()?;
            let mut ambient = r.ambient;
            ambient[3] = if ambient[3] > 0.0 { 0.0 } else { 1.0 };
            room_ops(
                s,
                Room {
                    ambient,
                    ..r.clone()
                },
                false,
            )
        }
        PlacementEdit::NextRoomRole => {
            let (m, _) = member()?;
            room_membership(
                s,
                p,
                Some(RoomMember {
                    role: next_role(m.role),
                    ..m
                }),
            )
        }
        PlacementEdit::RoomLocal { local, turn } => {
            let (_, r) = member()?;
            if !local.iter().chain(turn.iter()).all(|v| v.is_finite()) {
                return Err("Enter finite numeric values separated by commas.".into());
            }
            let (home, orient) = home_of(r);
            let [x, y, z] = turn.map(f64::to_radians);
            place(
                home + orient * glam::DVec3::from_array(local),
                orient * glam::DQuat::from_euler(glam::EulerRot::XYZ, x, y, z),
            )
        }
        PlacementEdit::ResetLocal => {
            let (_, r) = member()?;
            let (home, orient) = home_of(r);
            place(home, orient)
        }
        PlacementEdit::DetachRoom if p.room.is_none() => Ok(Vec::new()),
        PlacementEdit::DetachRoom => room_membership(s, p, None),
        PlacementEdit::JoinRoom { room } | PlacementEdit::AlignWith { room, .. } => {
            if s.rooms.contains_key(&pid) {
                return Err("A room cannot be parented to another room.".into());
            }
            if p.pin.is_some() {
                return Err("Release screen pinning before using room-local placement.".into());
            }
            let room = Pid(room);
            if !s.rooms.get(&room).is_some_and(|r| r.workspace == ws) {
                return Err("Select a room in this workspace.".into());
            }
            let join = room_membership(
                s,
                p,
                Some(RoomMember {
                    room,
                    role: p.room.map_or(RoomRole::Content, |m| m.role),
                }),
            )?;
            let PlacementEdit::AlignWith { anchor, .. } = edit else {
                return Ok(join);
            };
            let a = s
                .placements
                .get(&Pid(anchor))
                .filter(|a| a.workspace == ws)
                .ok_or("The anchor is unavailable.")?;
            let clearance = match a.room {
                Some(m) if m.room == room => match m.role {
                    RoomRole::Floor | RoomRole::Wall => 12.,
                    RoomRole::Desk | RoomRole::Computer => 80.,
                    RoomRole::Content => {
                        return Err("Choose a wall, desk or computer anchor.".into());
                    }
                },
                _ => return Err("Select an anchor in this room and workspace.".into()),
            };
            let orient = orientation_of(a);
            let at = glam::DVec3::from_array(a.pos.to_units())
                + orient * glam::DVec3::new(0., 0., clearance);
            let mut ops = place(at, orient)?;
            ops.extend(join);
            Ok(ops)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_scene::{NewWorkspace, Workspace};

    fn scene() -> (Scene, Pid) {
        let mut s = Scene::new();
        let ws = Pid::generate();
        s.apply(&SceneOp::AddWorkspace(Box::new(NewWorkspace {
            workspace: Workspace::new(ws, "Desk", 0),
            settings: Vec::new(),
        })))
        .expect("a workspace");
        let mut p = Placement::new(
            Pid::generate(),
            ws,
            Content::Native {
                kind: crate::sands::SQUARE.into(),
            },
            WorldPos::from_units([100., 50., 0.]),
            [248., 184.],
        );
        p.summary.title = "Study".into();
        let pid = p.pid;
        s.apply(&SceneOp::AddPlacement(Box::new(NewPlacement {
            placement: p,
            area: None,
            settings: Vec::new(),
            at: ZAt::Top,
        })))
        .expect("a placement");
        (s, pid)
    }
    fn run(s: &mut Scene, pid: Pid, e: PlacementEdit) -> Result<(), String> {
        for op in edit_ops(s, pid, e)? {
            s.apply(&op).map_err(|e| format!("{e:?}"))?;
        }
        Ok(())
    }
    fn near(a: [f64; 3], b: [f64; 3]) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-3)
    }

    #[test]
    fn an_item_made_a_room_is_renamed_gets_anchors_and_turns_its_ambient_off_and_on() {
        let (mut s, room) = scene();
        assert_eq!(
            room_facts(&s, &s.placements[&room]),
            None,
            "neither a room nor a member"
        );
        run(&mut s, room, PlacementEdit::MakeRoom).expect("made a room");
        assert_eq!(
            room_facts(&s, &s.placements[&room]),
            Some(RoomFacts::Room {
                name: "Study".into(),
                ambient: true
            })
        );
        assert!(
            run(&mut s, room, PlacementEdit::MakeRoom).is_err(),
            "already a room"
        );
        assert!(
            run(&mut s, room, PlacementEdit::RoomName("  ".into())).is_err(),
            "a name"
        );
        run(&mut s, room, PlacementEdit::RoomName(" Workshop ".into())).expect("renamed");
        run(&mut s, room, PlacementEdit::ToggleAmbient).expect("ambient off");
        assert_eq!(
            room_facts(&s, &s.placements[&room]),
            Some(RoomFacts::Room {
                name: "Workshop".into(),
                ambient: false
            })
        );
        assert!(
            setting(&s, room, METADATA).is_some_and(|m| m.contains("Workshop")),
            "the canvas API's metadata follows"
        );
        run(&mut s, room, PlacementEdit::ToggleAmbient).expect("ambient on");
        assert_eq!(s.rooms[&room].ambient[3], 1.0);
        run(&mut s, room, PlacementEdit::RoomAnchor(RoomAnchor::Floor)).expect("a floor");
        let floor = s
            .placements
            .values()
            .find(|p| p.pid != room)
            .expect("the floor proxy");
        assert_eq!(
            floor.room,
            Some(RoomMember {
                room,
                role: RoomRole::Floor
            })
        );
        s.apply(&SceneOp::SetPlacement {
            pid: room,
            value: P::Pos(WorldPos::from_units([900., 900., 0.])),
        })
        .expect("moved");
        run(&mut s, room, PlacementEdit::ResetRoom).expect("reset");
        assert!(near(s.placements[&room].pos.to_units(), [100., 50., 0.]));
    }

    #[test]
    fn a_member_steps_its_role_is_placed_in_its_rooms_frame_and_leaves() {
        let (mut s, room) = scene();
        run(&mut s, room, PlacementEdit::MakeRoom).expect("made a room");
        let turned = glam::DQuat::from_rotation_z(std::f64::consts::FRAC_PI_2)
            .to_array()
            .map(|a| a as f32);
        let r = Room {
            home_orient: turned,
            ..s.rooms[&room].clone()
        };
        s.apply(&SceneOp::SetRoom(Box::new(r))).expect("turned");
        run(&mut s, room, PlacementEdit::RoomAnchor(RoomAnchor::Desk)).expect("a desk");
        let desk = s
            .placements
            .values()
            .find(|p| p.pid != room)
            .expect("the desk")
            .pid;
        assert!(run(&mut s, desk, PlacementEdit::NextRoomRole).is_ok());
        assert!(
            matches!(room_facts(&s,&s.placements[&desk]),Some(RoomFacts::Member{ref role,..}) if &**role=="Computer")
        );
        run(
            &mut s,
            desk,
            PlacementEdit::RoomLocal {
                local: [10., 0., 5.],
                turn: [0., 0., 90.],
            },
        )
        .expect("placed");
        assert!(
            near(s.placements[&desk].pos.to_units(), [100., 60., 5.]),
            "10 along the room's x is 10 along the world's y: {:?}",
            s.placements[&desk].pos.to_units()
        );
        let Some(RoomFacts::Member { local, turn, .. }) = room_facts(&s, &s.placements[&desk])
        else {
            panic!("a member")
        };
        assert!(
            near(local, [10., 0., 5.]) && near(turn, [0., 0., 90.]),
            "read back as written: {local:?} {turn:?}"
        );
        run(&mut s, desk, PlacementEdit::ResetLocal).expect("reset");
        assert!(near(s.placements[&desk].pos.to_units(), [100., 50., 0.]));
        assert!(
            run(
                &mut s,
                desk,
                PlacementEdit::RoomLocal {
                    local: [f64::NAN, 0., 0.],
                    turn: [0.; 3]
                }
            )
            .is_err()
        );
        run(&mut s, desk, PlacementEdit::DetachRoom).expect("detached");
        assert_eq!(room_facts(&s, &s.placements[&desk]), None);
        assert!(
            run(&mut s, desk, PlacementEdit::NextRoomRole).is_err(),
            "join a room first"
        );
    }

    #[test]
    fn an_element_joins_a_room_where_it_stands_or_is_aligned_onto_its_desk() {
        let (mut s, room) = scene();
        run(&mut s, room, PlacementEdit::MakeRoom).expect("made a room");
        run(&mut s, room, PlacementEdit::RoomAnchor(RoomAnchor::Desk)).expect("a desk");
        let desk = s
            .placements
            .values()
            .find(|p| p.pid != room)
            .expect("the desk")
            .pid;
        let ws = s.placements[&room].workspace;
        let mut q = Placement::new(
            Pid::generate(),
            ws,
            Content::Native {
                kind: crate::sands::SQUARE.into(),
            },
            WorldPos::from_units([400., 300., 0.]),
            [100., 60.],
        );
        q.summary.title = "Note".into();
        let sand = q.pid;
        s.apply(&SceneOp::AddPlacement(Box::new(NewPlacement {
            placement: q,
            area: None,
            settings: Vec::new(),
            at: ZAt::Top,
        })))
        .expect("a sand");
        let choices = room_choices(&s, &s.placements[&sand]);
        assert_eq!(choices.len(), 2, "the room and its desk: {choices:?}");
        assert!(
            choices
                .iter()
                .any(|c| c.anchor.is_none() && c.caption.starts_with("Study · "))
        );
        assert!(
            choices
                .iter()
                .any(|c| c.anchor == Some(desk.0) && c.caption.contains(" / Desk · "))
        );
        assert!(
            room_choices(&s, &s.placements[&room]).is_empty(),
            "a room has no room parents"
        );
        run(&mut s, sand, PlacementEdit::JoinRoom { room: room.0 }).expect("joined");
        assert_eq!(
            s.placements[&sand].room,
            Some(RoomMember {
                room,
                role: RoomRole::Content
            })
        );
        assert!(
            near(s.placements[&sand].pos.to_units(), [400., 300., 0.]),
            "where it stood"
        );
        run(
            &mut s,
            sand,
            PlacementEdit::AlignWith {
                room: room.0,
                anchor: desk.0,
            },
        )
        .expect("aligned");
        let d = s.placements[&desk].pos.to_units();
        assert!(
            near(s.placements[&sand].pos.to_units(), [d[0], d[1], d[2] + 80.]),
            "80 above the desk: {:?}",
            s.placements[&sand].pos.to_units()
        );
        assert!(
            run(&mut s, room, PlacementEdit::JoinRoom { room: room.0 }).is_err(),
            "a room joins no room"
        );
        assert!(
            run(
                &mut s,
                sand,
                PlacementEdit::AlignWith {
                    room: room.0,
                    anchor: room.0
                }
            )
            .is_err(),
            "the room is no anchor"
        );
    }

    fn with_room() -> (Scene, Pid, Pid, Pid) {
        let (mut s, pid) = scene();
        let ws = s.placements[&pid].workspace;
        let ops = topology::edit(
            &s,
            ws,
            topology::Op::Room {
                id: None,
                name: "Desk room".into(),
                at: [0.; 3],
                rotation: lince_scene::IDENTITY,
                ambient: [1.; 4],
            },
        )
        .unwrap();
        for op in ops {
            s.apply(&op).unwrap();
        }
        let room = *s.rooms.keys().next().unwrap();
        (s, pid, ws, room)
    }

    fn check_canvas(s: &Scene, ws: Pid) {
        let index = snapshot::Index::new(s).unwrap();
        let view = View {
            output: 0,
            active: Some(ws),
            selected: Default::default(),
            locked: false,
        };
        let snapshot = snapshot::capture(s, &index, &view).unwrap();
        api::State::new(snapshot, factories::registry()).unwrap();
    }

    #[test]
    fn changing_the_room_keeps_an_attached_light_with_its_owner_through_recovery() {
        for attached_first in [true, false] {
            let (mut s, owner, ws, room) = with_room();
            let member = || topology::Op::Member {
                room: Some(room),
                item: owner,
                role: RoomRole::Desk,
            };
            if attached_first {
                run(&mut s, owner, PlacementEdit::EnableLight).unwrap();
                run(&mut s, owner, PlacementEdit::DisableLight).unwrap();
            }
            let edits = topology::edit(&s, ws, member()).unwrap();
            assert_eq!(edits.len(), if attached_first { 2 } else { 1 });
            for op in edits {
                s.apply(&op).unwrap();
            }
            if !attached_first {
                run(&mut s, owner, PlacementEdit::EnableLight).unwrap();
            }
            let light = light_of(&s, &s.placements[&owner]).unwrap().0.pid;
            assert_eq!(s.placements[&owner].room.unwrap().role, RoomRole::Desk);
            assert_eq!(
                s.placements[&light].room,
                Some(RoomMember {
                    room,
                    role: RoomRole::Content
                })
            );
            check_canvas(&s, ws);
            let bytes = lince_journal::snapshot::encode(&s, 1, 0);
            let mut saved = lince_journal::snapshot::decode(&bytes).unwrap().scene;
            run(&mut saved, owner, PlacementEdit::DetachRoom).unwrap();
            assert!(saved.placements[&light].room.is_none());
            assert!(saved.placements[&owner].room.is_none());
            check_canvas(&saved, ws);
            run(&mut saved, owner, PlacementEdit::JoinRoom { room: room.0 }).unwrap();
            assert_eq!(saved.placements[&light].room.unwrap().room, room);
            check_canvas(&saved, ws);
        }
    }

    #[test]
    fn room_membership_never_reparents_unrelated_or_protected_group_members() {
        let (mut s, owner, ws, room) = with_room();
        run(&mut s, owner, PlacementEdit::EnableLight).unwrap();
        let light = light_of(&s, &s.placements[&owner]).unwrap().0.pid;
        let group = s.placements[&owner].group.unwrap();
        assert!(topology::edit(&s, ws, topology::Op::Member {
            room: Some(room), item:light, role:RoomRole::Content,
        }).is_err());
        let rejected = |s: &Scene| {
            assert!(
                topology::edit(
                    s,
                    ws,
                    topology::Op::Member {
                        room: Some(room),
                        item: owner,
                        role: RoomRole::Content,
                    }
                )
                .is_err()
            );
            assert!(edit_ops(s, owner, PlacementEdit::JoinRoom { room: room.0 }).is_err());
        };
        for invalid in [
            light_link(owner, Pid::generate()),
            light_link(Pid::generate(), group),
            Value::Bool(true),
        ] {
            let mut bad = s.clone();
            bad.settings.insert((light, LIGHT_OWNER.into()), invalid);
            rejected(&bad);
        }
        for pid in [light, owner] {
            let mut bad = s.clone();
            bad.settings
                .insert((pid, "backend.slot".into()), Value::Text("private".into()));
            rejected(&bad);
        }
        let mut foreign = s.clone();
        foreign.placements.get_mut(&light).unwrap().workspace = Pid::generate();
        rejected(&foreign);
        let mut unrelated = s.placements[&owner].clone();
        unrelated.pid = Pid::generate();
        s.apply(&SceneOp::AddPlacement(Box::new(NewPlacement {
            placement: unrelated,
            area: None,
            settings: vec![],
            at: ZAt::Top,
        })))
        .unwrap();
        rejected(&s);
    }

    #[test]
    fn the_attached_lights_driver_steps_in_the_old_order() {
        let (mut s, pid) = scene();
        assert!(
            run(&mut s, pid, PlacementEdit::NextLightDrive).is_err(),
            "enable the attached light first"
        );
        run(&mut s, pid, PlacementEdit::EnableLight).expect("a light");
        let drive = |s: &Scene| {
            facts(s, pid, 1, std::path::Path::new("/nonexistent"))
                .expect("facts")
                .light
                .expect("its light")
                .drive
        };
        assert_eq!(&*drive(&s), "Constant");
        for name in ["Pending", "Completed", "Progress", "Constant"] {
            run(&mut s, pid, PlacementEdit::NextLightDrive).expect("the next driver");
            assert_eq!(&*drive(&s), name);
        }
    }

    #[test]
    fn a_kept_texture_is_the_materials_and_retry_writes_it_again() {
        let dir = std::env::temp_dir().join(format!("lince-item-texture-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(2048, 512, image::Rgba([10, 20, 30, 255]))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .expect("a PNG");
        let id = package_texture(&dir, &png).expect("kept");
        let kept = image::open(dir.join(&id).join("source.png")).expect("kept as a PNG");
        assert_eq!(
            (kept.width(), kept.height()),
            (1024, 256),
            "at most 1,024 px a side"
        );
        assert!(package_texture(&dir, b"untrusted non-image bytes").is_err());
        let (mut s, pid) = scene();
        assert!(
            run(&mut s, pid, PlacementEdit::RetryTexture).is_err(),
            "no local texture"
        );
        run(&mut s, pid, PlacementEdit::Texture(id.clone().into())).expect("named");
        let f = facts(&s, pid, 1, &dir).expect("facts");
        assert_eq!(
            f.material
                .as_ref()
                .map(|m| (&*m.texture, m.texture_status.clone())),
            Some(("Asset", None))
        );
        assert!(
            texture_missing(&s, pid, std::path::Path::new("/nonexistent")).is_some(),
            "another installation has no such file"
        );
        assert!(run(&mut s, pid, PlacementEdit::RetryTexture).is_ok());
        assert!(run(&mut s, pid, PlacementEdit::Texture("not hex".into())).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
