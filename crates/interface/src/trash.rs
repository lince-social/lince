//! The workspace trash's retention (P-45). A workspace in the trash (the setting
//! `workspace.trashed`, P-41) for longer than the retention (`trash.retention-days`, 10 days by
//! default) is purged when the program starts, as agreed with Elements
//! (`crates/workspace/HANDOFF.md`, "For the Program"), with everything only it holds: its
//! placements (members before their owners, a placement before what it reveals is let go), the
//! groups and rooms nothing else names, its settings, materials and lighting (they go with the
//! workspace), and its place in the outputs' records. What other workspaces hold of it lets go
//! first: a placement it revealed is shown always (the scene's rule for a lost trigger, J-23), an
//! override of a card of one of its Areas goes with the Area, a membership of one of its rooms
//! ends.
//!
//! The operations are chosen on a copy of the scene, each applied as it is chosen, so all of them
//! apply in order to the scene they were chosen from: the journal, whose copy is that scene, takes
//! them as one batch (not an undoable action).

use std::collections::BTreeSet;

use lince_scene::{
    ApplyError, Content, Output, Pid, PlacementValue, Scene, SceneOp, Text, Value, Visibility,
};

/// When workspace `ws` went to the trash (Unix ms), if it is there.
pub fn trashed_at(scene: &Scene, ws: Pid) -> Option<i64> {
    match scene
        .settings
        .get(&(ws, Text::from(crate::workspace::TRASHED)))
    {
        Some(Value::Int(t)) => Some(*t),
        _ => None,
    }
}

/// The workspaces of `scene` in the trash for at least the retention at `now_ms` (Unix ms), in
/// the workspaces' order: the trash shows them with no day left.
pub fn expired(scene: &Scene, now_ms: i64) -> Vec<Pid> {
    let keep = i64::from(crate::workspace::retention_days(scene)) * crate::workspace::DAY_MS;
    scene
        .workspaces_in_order()
        .into_iter()
        .filter(|w| trashed_at(scene, w.pid).is_some_and(|t| now_ms.saturating_sub(t) >= keep))
        .map(|w| w.pid)
        .collect()
}

/// Applies `op` to `s` and keeps it.
fn apply(s: &mut Scene, ops: &mut Vec<SceneOp>, op: SceneOp) -> Result<(), String> {
    s.apply(&op).map_err(|e| format!("{op:?}: {e}"))?;
    ops.push(op);
    Ok(())
}

/// The operations that purge workspace `ws` with what only it holds, and the scene after them.
/// `Err` when the workspace is unknown or an operation does not apply; nothing is changed then.
pub fn purge(scene: &Scene, ws: Pid) -> Result<(Scene, Vec<SceneOp>), String> {
    if !scene.workspaces.contains_key(&ws) {
        return Err(format!("no workspace {ws}"));
    }
    let mut s = scene.clone();
    let mut ops = Vec::new();
    let mut going: BTreeSet<Pid> = s
        .placements
        .values()
        .filter(|p| p.workspace == ws)
        .map(|p| p.pid)
        .collect();
    loop {
        let more: Vec<Pid> = s
            .placements
            .values()
            .filter(|p| {
                !going.contains(&p.pid)
                    && matches!(&p.content, Content::Member { owner, .. } if going.contains(owner))
            })
            .map(|p| p.pid)
            .collect();
        if more.is_empty() {
            break;
        }
        going.extend(more);
    }
    let rooms: BTreeSet<Pid> = s
        .rooms
        .values()
        .filter(|r| r.workspace == ws)
        .map(|r| r.pid)
        .collect();
    let staying: Vec<(Pid, Visibility, Option<lince_scene::RoomMember>)> = s
        .placements
        .values()
        .filter(|p| !going.contains(&p.pid))
        .map(|p| (p.pid, p.visibility, p.room))
        .collect();
    for (pid, visibility, room) in staying {
        if matches!(visibility, Visibility::Reveal { trigger, .. } if going.contains(&trigger)) {
            apply(
                &mut s,
                &mut ops,
                SceneOp::SetPlacement {
                    pid,
                    value: PlacementValue::Visibility(Visibility::Always),
                },
            )?;
        }
        if room.is_some_and(|r| rooms.contains(&r.room)) {
            apply(
                &mut s,
                &mut ops,
                SceneOp::SetPlacement {
                    pid,
                    value: PlacementValue::Room(None),
                },
            )?;
        }
    }
    let other_rooms: Vec<lince_scene::Room> = s
        .rooms
        .values()
        .filter(|r| !rooms.contains(&r.pid) && r.parent.is_some_and(|p| rooms.contains(&p)))
        .cloned()
        .collect();
    for mut r in other_rooms {
        r.parent = None;
        apply(&mut s, &mut ops, SceneOp::SetRoom(Box::new(r)))?;
    }
    let mut groups: BTreeSet<Pid> = going
        .iter()
        .filter_map(|p| s.placements.get(p).and_then(|p| p.group))
        .collect();
    let mut up: Vec<Pid> = groups.iter().copied().collect();
    while let Some(g) = up.pop() {
        if let Some(parent) = s.groups.get(&g).and_then(|g| g.parent)
            && groups.insert(parent)
        {
            up.push(parent);
        }
    }
    let mut left: Vec<Pid> = going.into_iter().collect();
    while !left.is_empty() {
        let mut held = Vec::new();
        for pid in left.iter().copied() {
            match s.apply(&SceneOp::RemovePlacement(pid)) {
                Ok(_) => ops.push(SceneOp::RemovePlacement(pid)),
                Err(ApplyError::InUse(_)) => held.push(pid),
                Err(e) => return Err(format!("removing {pid}: {e}")),
            }
        }
        if held.len() == left.len() {
            let ring = held.iter().copied().find(|p| {
                s.placements
                    .get(p)
                    .is_some_and(|p| matches!(p.visibility, Visibility::Reveal { .. }))
            });
            let Some(pid) = ring else {
                return Err(format!("{} placements stay in use", held.len()));
            };
            apply(
                &mut s,
                &mut ops,
                SceneOp::SetPlacement {
                    pid,
                    value: PlacementValue::Visibility(Visibility::Always),
                },
            )?;
        }
        left = held;
    }
    remove_unnamed(
        &mut s,
        &mut ops,
        groups,
        |s, g| {
            s.placements.values().any(|p| p.group == Some(g))
                || s.groups.values().any(|o| o.parent == Some(g))
        },
        SceneOp::RemoveGroup,
    );
    remove_unnamed(
        &mut s,
        &mut ops,
        rooms,
        |s, r| {
            s.placements
                .values()
                .any(|p| p.room.is_some_and(|m| m.room == r))
                || s.rooms.values().any(|o| o.parent == Some(r))
        },
        SceneOp::RemoveRoom,
    );
    apply(&mut s, &mut ops, SceneOp::RemoveWorkspace(ws))?;
    let outputs: Vec<(Text, Output)> = s
        .outputs
        .iter()
        .filter(|(_, o)| o.workspace == Some(ws) || o.history.contains(&ws))
        .map(|(k, o)| (k.clone(), o.clone()))
        .collect();
    for (key, o) in outputs {
        let kept = Output {
            workspace: o.workspace.filter(|w| *w != ws),
            history: o.history.into_iter().filter(|w| *w != ws).collect(),
        };
        let output = (kept.workspace.is_some() || !kept.history.is_empty()).then(|| Box::new(kept));
        apply(&mut s, &mut ops, SceneOp::SetOutput { key, output })?;
    }
    Ok((s, ops))
}

/// Removes each of `candidates` once `named` no longer holds for it, until none more can go; what
/// is still named stays.
fn remove_unnamed(
    s: &mut Scene,
    ops: &mut Vec<SceneOp>,
    mut candidates: BTreeSet<Pid>,
    named: impl Fn(&Scene, Pid) -> bool,
    remove: fn(Pid) -> SceneOp,
) {
    loop {
        let free: Vec<Pid> = candidates
            .iter()
            .copied()
            .filter(|&c| !named(s, c))
            .collect();
        if free.is_empty() {
            return;
        }
        for c in free {
            candidates.remove(&c);
            if s.apply(&remove(c)).is_ok() {
                ops.push(remove(c));
            }
        }
    }
}

/// What the start's purge did.
#[derive(Debug, Default)]
pub struct Purged {
    /// The operations, in order: one batch.
    pub ops: Vec<SceneOp>,
    /// The workspaces purged, by name.
    pub names: Vec<Text>,
    /// Why a workspace that was due stays in the trash.
    pub failed: Vec<String>,
}

/// Purges every workspace due at `now_ms` from `scene`, in place. A workspace whose purge cannot
/// be worked out stays in the trash, and the reason is kept.
pub fn purge_expired(scene: &mut Scene, now_ms: i64) -> Purged {
    let mut out = Purged::default();
    for ws in expired(scene, now_ms) {
        let name = scene
            .workspaces
            .get(&ws)
            .map(|w| w.name.clone())
            .unwrap_or_default();
        match purge(scene, ws) {
            Ok((after, ops)) => {
                *scene = after;
                out.ops.extend(ops);
                out.names.push(name);
            }
            Err(e) => out.failed.push(format!("“{name}”: {e}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adding::new_placement;
    use lince_scene::{
        Area, Group, InstanceSpec, Lighting, MaterialSpec, NewPlacement, NewWorkspace, Room,
        RoomMember, RoomRole, Spatial, Workspace as SavedWorkspace, WorldPos, ZAt,
    };

    const DAY: i64 = crate::workspace::DAY_MS;

    /// A scene built op by op, the ops kept (for a journal).
    #[derive(Default)]
    struct Build {
        s: Scene,
        ops: Vec<SceneOp>,
    }

    impl Build {
        fn op(&mut self, op: SceneOp) {
            self.s.apply(&op).unwrap_or_else(|e| panic!("{op:?}: {e}"));
            self.ops.push(op);
        }

        fn ws(&mut self, name: &str, order: i32) -> Pid {
            let pid = Pid::generate();
            self.op(SceneOp::AddWorkspace(Box::new(NewWorkspace {
                workspace: SavedWorkspace::new(pid, name, order),
                settings: vec![("note".into(), Value::Int(1))],
            })));
            pid
        }

        fn add(&mut self, ws: Pid, content: Content, area: bool) -> Pid {
            let mut p = new_placement(content, [0.0, 0.0], [100.0, 100.0], "item");
            p.workspace = ws;
            let pid = p.pid;
            let area = area.then(|| Area::new(pid));
            self.op(SceneOp::AddPlacement(Box::new(NewPlacement {
                placement: p,
                at: ZAt::Top,
                area,
                settings: vec![("k".into(), Value::Bool(true))],
            })));
            pid
        }

        fn seed(&mut self, ws: Pid) {
            for op in crate::elements::seed(&self.s, ws).expect("seeded") {
                self.op(op);
            }
        }

        fn trash(&mut self, ws: Pid, at: i64) {
            self.op(SceneOp::Setting {
                pid: ws,
                key: crate::workspace::TRASHED.into(),
                value: Some(Value::Int(at)),
            });
        }
    }

    /// A trashed workspace past the retention goes with everything only it holds; what other
    /// workspaces hold of it lets go; a workspace trashed more recently stays; the operations apply
    /// in order to the scene they came from (the journal's copy).
    #[test]
    fn a_workspace_past_the_retention_is_purged_with_what_only_it_holds() {
        let mut b = Build::default();
        let (graph, old, recent) = (b.ws("Graph", 0), b.ws("Old", 1), b.ws("Recent", 2));
        b.seed(old);
        let area = b.add(old, Content::Area, true);
        let member_here = b.add(
            old,
            Content::Member {
                owner: area,
                key: 7,
                record: "r7".into(),
            },
            false,
        );
        let member_there = b.add(
            graph,
            Content::Member {
                owner: area,
                key: 8,
                record: "r8".into(),
            },
            false,
        );
        let (parent, group) = (Pid::generate(), Pid::generate());
        b.op(SceneOp::AddGroup {
            group: Box::new(Group {
                pid: parent,
                parent: None,
                name: None,
                orientation: None,
            }),
            settings: Vec::new(),
        });
        b.op(SceneOp::AddGroup {
            group: Box::new(Group {
                pid: group,
                parent: Some(parent),
                name: None,
                orientation: None,
            }),
            settings: Vec::new(),
        });
        let cards: Vec<Pid> = (0..2)
            .map(|_| {
                b.add(
                    old,
                    Content::Native {
                        kind: "test.card".into(),
                    },
                    false,
                )
            })
            .collect();
        for c in &cards {
            b.op(SceneOp::SetPlacement {
                pid: *c,
                value: PlacementValue::Group(Some(group)),
            });
        }
        let room = |workspace: Pid, parent: Option<Pid>| Room {
            pid: Pid::generate(),
            workspace,
            name: "Room".into(),
            home: WorldPos::ORIGIN,
            home_orient: lince_scene::IDENTITY,
            ambient: [1.0; 4],
            parent,
        };
        let hall = room(old, None);
        let nook = room(old, Some(hall.pid));
        let (hall_pid, nook_pid) = (hall.pid, nook.pid);
        b.op(SceneOp::AddRoom {
            room: Box::new(hall),
            settings: Vec::new(),
        });
        b.op(SceneOp::AddRoom {
            room: Box::new(nook),
            settings: Vec::new(),
        });
        b.op(SceneOp::SetPlacement {
            pid: cards[0],
            value: PlacementValue::Room(Some(RoomMember {
                room: nook_pid,
                role: RoomRole::Content,
            })),
        });
        let model = b.add(
            old,
            Content::Model {
                source: "0123456789abcdef0123456789abcdef".into(),
            },
            false,
        );
        b.op(SceneOp::SetSpatial {
            pid: model,
            spatial: Some(Box::new(Spatial::Instance(InstanceSpec {
                scale: 1.0,
                budget: None,
            }))),
        });
        b.op(SceneOp::SetMaterial(Box::new(MaterialSpec::new(
            Pid::generate(),
            old,
        ))));
        b.op(SceneOp::SetLighting {
            workspace: old,
            lighting: Some(Lighting::default()),
        });
        let revealed = b.add(
            graph,
            Content::Native {
                kind: "test.tip".into(),
            },
            false,
        );
        b.op(SceneOp::SetPlacement {
            pid: revealed,
            value: PlacementValue::Visibility(Visibility::Reveal {
                trigger: cards[1],
                hide_ms: 500,
            }),
        });
        b.op(SceneOp::SetOutput {
            key: "window0".into(),
            output: Some(Box::new(Output {
                workspace: Some(old),
                history: vec![recent, graph],
            })),
        });
        let now = 1_000 * DAY;
        b.trash(old, now - 11 * DAY);
        b.trash(recent, now - 2 * DAY);
        let mut s = b.s;
        s.check().expect("consistent before");
        assert_eq!(expired(&s, now), [old]);
        assert_eq!(
            expired(&s, now - DAY - 1),
            Vec::<Pid>::new(),
            "a day earlier Old had a day left"
        );

        let before = s.clone();
        let purged = purge_expired(&mut s, now);
        assert!(purged.failed.is_empty(), "{:?}", purged.failed);
        assert_eq!(purged.names, [Text::from("Old")]);
        s.check().expect("consistent after");
        assert!(
            !s.workspaces.contains_key(&old)
                && s.workspaces.contains_key(&recent)
                && s.workspaces.contains_key(&graph)
        );
        assert!(
            s.placements.values().all(|p| p.workspace != old),
            "its placements went"
        );
        assert!(
            !s.placements.contains_key(&member_here) && !s.placements.contains_key(&member_there),
            "its Area's overrides went, also the one in Graph"
        );
        assert!(
            !s.groups.contains_key(&group) && !s.groups.contains_key(&parent),
            "its groups and their parent"
        );
        assert!(
            !s.rooms.contains_key(&hall_pid) && !s.rooms.contains_key(&nook_pid),
            "its rooms"
        );
        assert!(
            s.spatial.is_empty() && s.materials.is_empty() && s.lighting.is_empty(),
            "its 3D records"
        );
        assert!(
            s.settings
                .keys()
                .all(|(owner, _)| *owner != old && *owner != area),
            "its settings and its placements'"
        );
        assert_eq!(
            s.placements[&revealed].visibility,
            Visibility::Always,
            "what it revealed is shown always"
        );
        assert_eq!(
            s.outputs[&Text::from("window0")],
            Output {
                workspace: None,
                history: vec![recent, graph]
            },
            "the output forgets it"
        );
        let mut replay = before;
        for op in &purged.ops {
            replay.apply(op).unwrap_or_else(|e| panic!("{op:?}: {e}"));
        }
        assert_eq!(replay, s);
        assert!(purge_expired(&mut s, now).ops.is_empty());
        assert_eq!(expired(&s, now + 8 * DAY), [recent]);
    }

    /// The retention is the scene's setting; reveals that hold each other in a ring are broken.
    #[test]
    fn the_retention_is_the_scenes_and_a_ring_of_reveals_is_broken() {
        let mut b = Build::default();
        let (keep, gone) = (b.ws("Keep", 0), b.ws("Gone", 1));
        let (x, y) = (
            b.add(gone, Content::Empty, false),
            b.add(gone, Content::Empty, false),
        );
        b.op(SceneOp::SetPlacement {
            pid: x,
            value: PlacementValue::Visibility(Visibility::Reveal {
                trigger: y,
                hide_ms: 1,
            }),
        });
        b.op(SceneOp::SetPlacement {
            pid: y,
            value: PlacementValue::Visibility(Visibility::Reveal {
                trigger: x,
                hide_ms: 1,
            }),
        });
        b.op(SceneOp::Setting {
            pid: Pid::NIL,
            key: "trash.retention-days".into(),
            value: Some(Value::Int(1)),
        });
        b.trash(gone, 0);
        let mut s = b.s;
        assert!(expired(&s, DAY - 1).is_empty());
        assert_eq!(expired(&s, DAY), [gone], "one day's retention");
        let purged = purge_expired(&mut s, DAY);
        assert!(purged.failed.is_empty(), "{:?}", purged.failed);
        assert_eq!(s.workspaces.keys().copied().collect::<Vec<_>>(), [keep]);
        assert!(s.placements.is_empty());
        s.check().expect("consistent");
    }

    /// The purge at start, with the journal and the null Stage: a scene saved with Graph, Old
    /// (trashed 11 days ago; its corner mark reveals a tip in Graph) and Recent (trashed 2 days
    /// ago). At the next start Old is purged before anything is placed and the journal takes the
    /// purge as a batch; the Stage places Graph's canvas and holds Recent until it is restored, and
    /// has Old nowhere. After another restart Old is gone for good and the tip shows always.
    #[test]
    fn a_purged_workspace_is_placed_nowhere_and_stays_gone_after_a_restart() {
        use lince_journal::{Journal, Options};
        use lince_scene::{Batch, Cameras};
        use std::time::Duration;
        let dir = tempfile::tempdir().expect("temp dir");
        let now = 1_000 * DAY;
        let mut b = Build::default();
        let (graph, old, recent) = (b.ws("Graph", 0), b.ws("Old", 1), b.ws("Recent", 2));
        for ws in [graph, old, recent] {
            b.seed(ws);
        }
        let tip = b.add(
            graph,
            Content::Native {
                kind: "test.tip".into(),
            },
            false,
        );
        let corner = crate::elements::saved(&b.s, old)
            .into_iter()
            .find(|e| e.kind == lince_workspace::Kind::CornerMark)
            .expect("Old's corner mark")
            .pid;
        b.op(SceneOp::SetPlacement {
            pid: tip,
            value: PlacementValue::Visibility(Visibility::Reveal {
                trigger: corner,
                hide_ms: 500,
            }),
        });
        b.trash(old, now - 11 * DAY);
        b.trash(recent, now - 2 * DAY);
        let (journal, recovered, mut senders) =
            Journal::open(dir.path(), Options::default()).expect("a journal");
        assert!(recovered.scene.workspaces.is_empty());
        senders[0].push(Batch {
            group: 0,
            ops: b.ops.clone(),
        });
        senders[0]
            .flush_blocking(Duration::from_secs(10))
            .expect("saved");
        drop(senders);
        journal.close();
        let (journal, recovered, mut senders) =
            Journal::open(dir.path(), Options::default()).expect("the journal again");
        let mut scene = recovered.scene;
        assert_eq!(scene, b.s, "saved whole");
        let purged = purge_expired(&mut scene, now);
        assert_eq!(purged.names, [Text::from("Old")]);
        senders[0].push(Batch {
            group: 0,
            ops: purged.ops,
        });
        senders[0]
            .flush_blocking(Duration::from_secs(10))
            .expect("the purge saved");
        drop(senders);
        journal.close();
        let (others, held, order) = crate::spaces::loads(&scene, graph, std::path::Path::new(""));
        assert!(others.is_empty());
        assert_eq!(held.iter().map(|l| l.pid).collect::<Vec<_>>(), [recent]);
        assert_eq!(order, [graph]);
        let (stage_ends, content, dynamics) = lince_wire::channels().expect("rings");
        let (stage, _grants, (placed, old_at, recent_back)) =
            lince_stage::harness::spawn_null_with(
                lince_stage::harness::NullStageConfig::default(),
                stage_ends,
                move |s| {
                    let canvas = s.add_workspace();
                    let v = s.add_view(0, canvas);
                    s.set_camera(v, [0.0, 0.0], 1.0);
                    s.set_workspace_pid(canvas, graph);
                    let (mut ext, _adder) =
                        crate::adding::Ext::new(None, canvas, graph, None).expect("the extension");
                    ext.spaces_mut().placed(graph, canvas, Cameras::default());
                    let placed = ext.place_saved(s, others, held, &order).len();
                    let old_at = ext.spaces_mut().stage_of(old);
                    let recent_back = ext
                        .spaces_mut()
                        .restore(s, recent)
                        .map(|(p, _)| p.elements.len());
                    ((placed, old_at, recent_back), ext)
                },
            )
            .expect("the null Stage");
        assert_eq!(
            (placed, old_at),
            (0, None),
            "Old is placed nowhere, Recent waits in the trash"
        );
        assert_eq!(
            recent_back,
            Some(crate::elements::saved(&scene, recent).len()),
            "Recent comes back from the trash with its elements"
        );
        stage.stop().expect("a clean stop");
        drop((content, dynamics));
        let (journal, recovered, _senders) =
            Journal::open(dir.path(), Options::default()).expect("the journal once more");
        let s = recovered.scene;
        assert!(!s.workspaces.contains_key(&old) && s.workspaces.contains_key(&recent));
        assert_eq!(s.placements[&tip].visibility, Visibility::Always);
        assert_eq!(s, scene, "the purged scene");
        s.check().expect("consistent");
        journal.close();
    }
}
