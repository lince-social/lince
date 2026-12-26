use super::*;
use lince_scene::{Content, Dim, PlacementFlags as Flags};
use std::collections::BTreeMap;

pub(super) struct Index {
    pub spaces: BTreeMap<u64, Pid>,
    pub items: BTreeMap<String, Pid>,
    pub groups: BTreeMap<String, Pid>,
}
pub(crate) fn workspace_id(s: &Scene, pid: Pid) -> u64 {
    match s.settings.get(&(pid, "canvas.workspace-id".into())) {
        Some(Value::Int(id)) if *id > 0 => *id as u64,
        _ => (pid.0 as u64 & ((1 << 52) - 1)).max(1),
    }
}
impl Index {
    pub fn new(s: &Scene) -> Result<Self, String> {
        let mut spaces = BTreeMap::new();
        for ws in s.workspaces.values().filter(|w| {
            crate::trash::trashed_at(s, w.pid).is_none()
                && setting(s, w.pid, crate::practice::KEY).is_none()
        }) {
            let id = workspace_id(s, ws.pid);
            if spaces.insert(id, ws.pid).is_some() {
                return Err("Duplicate workspace identity.".into());
            }
        }
        let visible: BTreeSet<_> = spaces.values().copied().collect();
        let mut items = BTreeMap::new();
        for p in s.placements.values().filter(|p| {
            visible.contains(&p.workspace)
                && kanban::owner(s, p.pid).is_none()
                && setting(s, p.pid, crate::practice::KEY).is_none()
        }) {
            if items.insert(placement_id(s, p.pid), p.pid).is_some() {
                return Err("Duplicate placement identity.".into());
            }
        }
        for r in s
            .rooms
            .values()
            .filter(|r| visible.contains(&r.workspace) && !s.placements.contains_key(&r.pid))
        {
            if items.insert(placement_id(s, r.pid), r.pid).is_some() {
                return Err("Duplicate room identity.".into());
            }
        }
        let groups = s
            .groups
            .keys()
            .map(|&pid| {
                (
                    setting(s, pid, "canvas.group-id")
                        .map(str::to_owned)
                        .unwrap_or_else(|| uid("group", pid)),
                    pid,
                )
            })
            .collect();
        Ok(Self {
            spaces,
            items,
            groups,
        })
    }
}

pub(super) fn axis([x, y, z]: [f64; 3]) -> [f64; 3] {
    [x, z, y]
}
pub(super) fn rotation([x, y, z, w]: [f64; 4]) -> [f64; 4] {
    glam::DQuat::from_xyzw(-x, -z, -y, w).normalize().to_array()
}
fn pose(p: &lince_scene::Placement) -> api::Pose {
    api::Pose {
        position: axis(p.pos.to_units()),
        rotation: rotation(
            p.orientation
                .unwrap_or(lince_scene::IDENTITY)
                .map(f64::from),
        ),
    }
}

pub(super) fn room_placement(r: &lince_scene::Room) -> lince_scene::Placement {
    let mut root =
        lince_scene::Placement::new(r.pid, r.workspace, Content::Empty, r.home, [480., 320.]);
    root.orientation = Some(r.home_orient);
    root.summary.title = r.name.clone();
    root
}
fn spatial_metadata(s: &Scene, i: &Index, p: &lince_scene::Placement, m: &mut api::Metadata) {
    use api::appearance::{self, ShadowQuality};
    use lince_scene::{
        RoomRole,
        spatial::{MATERIAL_KEY, Spatial, Texture},
    };
    m.room = s.rooms.get(&p.pid).map(|r| api::room::Room {
        name: r.name.to_string(),
        home: api::Pose {
            position: axis(r.home.to_units()),
            rotation: rotation(r.home_orient.map(f64::from)),
        },
        ambient_enabled: r.ambient[3] > 0.,
    });
    let saved = m.room_member.take();
    m.room_member = p.room.and_then(|member| {
        let room = s
            .placements
            .get(&member.room)
            .cloned()
            .or_else(|| s.rooms.get(&member.room).map(room_placement))?;
        let parent = saved
            .as_ref()
            .and_then(|m| m.parent.as_ref())
            .and_then(|name| {
                let anchor = s.placements.get(i.items.get(name)?)?;
                (anchor.workspace == p.workspace
                    && anchor.room.is_some_and(|m| m.room == member.room))
                .then_some((name.clone(), anchor))
            });
        let local =
            api::room::relative(&pose(parent.as_ref().map_or(&room, |(_, p)| *p)), &pose(p));
        let role = match member.role {
            RoomRole::Content => api::room::Role::Content,
            RoomRole::Floor => api::room::Role::Floor,
            RoomRole::Wall => api::room::Role::Wall,
            RoomRole::Desk => api::room::Role::Desk,
            RoomRole::Computer => api::room::Role::Computer,
        };
        Some(api::room::Member {
            room: placement_id(s, room.pid),
            parent: parent.map(|(name, _)| name),
            local,
            role,
        })
    });
    m.material = s
        .settings
        .get(&(p.pid, MATERIAL_KEY.into()))
        .and_then(|v| match v {
            Value::Pid(id) => s.materials.get(id),
            _ => None,
        })
        .map(|a| appearance::Material {
            lit: a.lit,
            color: a.colour,
            texture: match &a.texture {
                Texture::Plain => appearance::Texture::Plain,
                Texture::Grain => appearance::Texture::Grain,
                Texture::Tiles { .. } => appearance::Texture::Tiles,
                Texture::Brushed => appearance::Texture::Brushed,
                Texture::Asset(id) => appearance::Texture::Asset { id: id.to_string() },
            },
            repeat: [a.repeat; 2],
            roughness: a.roughness,
            metallic: a.metallic,
            emissive: a.emissive,
            cast_shadows: a.cast_shadows,
            receive_shadows: a.receive_shadows,
        });
    let drive = m.light.as_ref().map(|l| l.drive).unwrap_or_default();
    m.light = match s.spatial.get(&p.pid) {
        Some(Spatial::Light(l)) => Some(appearance::Light {
            enabled: l.enabled,
            position: axis(p.pos.to_units()),
            color: l.colour,
            intensity: l.intensity,
            range: l.range,
            shadows: match l.shadow {
                Some(256) => ShadowQuality::Low,
                Some(512) => ShadowQuality::Medium,
                Some(1024) => ShadowQuality::High,
                _ => ShadowQuality::Disabled,
            },
            drive,
        }),
        _ => None,
    };
}

pub(super) fn capture(s: &Scene, i: &Index, view: &View) -> Result<api::Snapshot, String> {
    let mut workspaces = Vec::new();
    let mut placements = Vec::new();
    let lookup: BTreeMap<_, _> = i.spaces.iter().map(|(id, pid)| (*pid, *id)).collect();
    let groups: BTreeMap<_, _> = i.groups.iter().map(|(name, pid)| (*pid, name)).collect();
    for ws in s.workspaces_in_order() {
        let Some(&id) = lookup.get(&ws.pid) else {
            continue;
        };
        let [x, y, _] = ws.cameras.flat.centre.to_units();
        let cam = ws.cameras.spatial;
        let rotation =
            glam::Quat::from_array(rotation(cam.orient.map(f64::from)).map(|x| x as f32));
        let (yaw, pitch, _) = rotation.to_euler(glam::EulerRot::YXZ);
        workspaces.push(api::Workspace {
            tiling: tiling::capture(s, &ws.arrangement, &i.items),
            dynamics: crate::workspace::config::saved(s, ws.pid, ws.physics),
            style: crate::theme::workspace(s, ws.pid)?,
            environment: super::environment::capture(s, ws.pid)?,

            id,
            name: ws.name.to_string(),
            center: [x, y],
            zoom: ws.cameras.flat.zoom,
            view: Some(api::View {
                spatial: ws.cameras.dim == Dim::Spatial,
                position: axis(cam.pos.to_units()),
                yaw: yaw.into(),
                pitch: f64::from(pitch).clamp(-1.570795, 1.570795),
                plane: ws.view3d.working_plane,
                selection_depth: ws.view3d.selection_depth,
            }),
        });
        let implicit = s
            .rooms
            .values()
            .filter(|r| r.workspace == ws.pid && !s.placements.contains_key(&r.pid))
            .map(room_placement);
        let explicit = ws
            .z_order
            .iter()
            .filter_map(|pid| s.placements.get(pid).cloned());
        for p in implicit.chain(explicit) {
            let p = &p;
            let pid = p.pid;
            let key = placement_id(s, pid);
            if !i.items.contains_key(&key) {
                continue;
            }
            let mut meta: api::Metadata = setting(s, pid, METADATA)
                .map(serde_json::from_str)
                .transpose()
                .map_err(|e| e.to_string())?
                .unwrap_or_default();
            let [x, y, z] = p.pos.to_units();
            meta.spatial = api::Spatial {
                elevation: z,
                rotation: pose(p).rotation,
                depth: (p.depth > 0.).then(|| p.depth.into()),
                world_pinned: p.flags.has(Flags::WORLD_PINNED),
            };
            use api::declaration::Visibility as Rule;
            use lince_scene::Visibility;
            meta.visibility = match p.visibility {
                Visibility::Always => None,
                Visibility::EditMode => Some(Rule::EditMode),
                Visibility::OnDemand => Some(Rule::OnDemand),
                Visibility::Reveal { trigger, hide_ms }
                    if s.placements
                        .get(&trigger)
                        .is_some_and(|t| t.workspace == p.workspace && !protected(s, t))
                        && i.items.contains_key(&placement_id(s, trigger)) =>
                {
                    Some(Rule::Reveal {
                        trigger: placement_id(s, trigger),
                        hide_ms,
                    })
                }
                Visibility::Reveal { .. } => Some(Rule::OnDemand),
            };
            meta.target = match s
                .settings
                .get(&(pid, crate::sands::key::LOCAL_TARGET.into()))
            {
                Some(Value::Pid(target))
                    if s.placements.get(target).is_some_and(|target| {
                        target.workspace == p.workspace && !protected(s, target)
                    }) && *target != pid
                        && i.items.contains_key(&placement_id(s, *target)) =>
                {
                    Some(placement_id(s, *target))
                }
                _ => None,
            };
            meta.tokens = setting(s, pid, crate::theme::ITEM_KEY)
                .and_then(crate::theme::tokens_of)
                .map(|own| {
                    own.0
                        .into_iter()
                        .map(|(key, value)| (key.identifier().into(), value.display()))
                        .collect()
                })
                .unwrap_or_default();
            meta.follow_slope = p.flags.has(Flags::FOLLOW_SLOPE);
            meta.pinned = p.pin.map(|pin| api::Pinned {
                anchor: pin.anchor.map(f64::from),
                offset: pin.offset.map(f64::from),
                scale: pin.scale.into(),
            });
            meta.order = p.layer.into();
            spatial_metadata(s, i, p, &mut meta);
            let component = factories::capture(s, p)?;
            placements.push(api::Placement {
                id: key,
                workspace: id,
                component,
                geometry: api::Geometry {
                    position: [x, y],
                    size: p.natural.map(f64::from),
                },
                selected: view.selected.contains(&pid),
                group: p
                    .group
                    .and_then(|pid| groups.get(&pid).map(|s| s.to_string())),
                metadata: meta,
            });
        }
    }
    let active = view
        .active
        .and_then(|pid| lookup.get(&pid).copied())
        .or_else(|| workspaces.first().map(|w| w.id))
        .ok_or("No local workspace is open.")?;
    Ok(api::Snapshot {
        revision: 0,
        active_workspace: active,
        workspaces,
        placements,
        next_offset: None,
    })
}

pub(super) fn protected(s: &Scene, p: &lince_scene::Placement) -> bool {
    s.settings.contains_key(&(p.pid, "backend.area".into()))
        || matches!(
            &p.content,
            Content::Program { .. }
                | Content::Member { .. }
                | Content::Record { owner: Some(_), .. }
        )
        || matches!(&p.content, Content::Native { kind } if protected_kind(kind))
        || setting(s, p.pid, crate::practice::KEY).is_some()
}

pub(super) fn protected_kind(kind: &str) -> bool {
    crate::store::COMPONENTS
        .iter()
        .any(|component| (component.is_default)(kind))
        || matches!(
            kind,
            "spaces.physical"
                | "spaces.configuration"
                | "editor"
                | "ide.castle"
                | "fiote.dashboard"
                | "records.record-castle"
                | "records.record-view"
        )
}
