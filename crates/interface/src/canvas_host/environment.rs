use super::api::declaration::space::{KEY, Space};
use super::api::declaration::{Environment, Lighting};
use lince_scene::{Pid, Scene, SceneOp, Value, View3d, WorkspaceValue};

const VIEWS: &str = "workspace.named-views";

pub(super) fn capture(scene: &Scene, pid: Pid) -> Result<Environment, String> {
    let current = scene
        .workspaces
        .get(&pid)
        .ok_or("Workspace unavailable.")?
        .view3d;
    let defaults = View3d::default();
    let views = match scene.settings.get(&(pid, VIEWS.into())) {
        None => Default::default(),
        Some(Value::Text(raw)) if raw.len() <= 65536 => {
            serde_json::from_str(raw).map_err(|e| e.to_string())?
        }
        _ => return Err("Invalid named workspace views.".into()),
    };
    let value = Environment {
        space: match scene.settings.get(&(pid, KEY.into())) {
            Some(Value::Text(raw)) => Some(Box::new(Space::decode(
                crate::workspace::space::source(scene, pid)
                    .as_deref()
                    .unwrap_or(raw),
            )?)),
            None => None,
            _ => return Err("Invalid spatial environment.".into()),
        },
        lighting: scene.lighting.get(&pid).map(|l| Lighting {
            ambient: l.ambient,
            exposure: l.exposure_ev100,
        }),
        working_plane: (current.working_plane != defaults.working_plane)
            .then_some(current.working_plane),
        selection_depth: (current.selection_depth != defaults.selection_depth)
            .then_some(current.selection_depth),
        views,
    };
    value.validate()?;
    Ok(value)
}

pub(super) fn operations(
    pid: Pid,
    before: &Environment,
    after: &Environment,
    ops: &mut Vec<SceneOp>,
) -> Result<(), String> {
    after.validate()?;
    if before.space.is_none()
        && let Some(s) = &after.space
    {
        ops.push(SceneOp::SetWorkspace {
            pid,
            value: WorkspaceValue::Cameras(crate::workspace::space::cameras(s)),
        });
    }
    if before.space != after.space {
        let raw = after
            .space
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(|e| e.to_string())?;
        ops.push(SceneOp::Setting {
            pid,
            key: KEY.into(),
            value: raw.map(|s| Value::Text(s.into())),
        });
        ops.push(SceneOp::Setting {
            pid,
            key: crate::workspace::space::FRAME.into(),
            value: None,
        });
    }
    if before.lighting != after.lighting {
        ops.push(SceneOp::SetLighting {
            workspace: pid,
            lighting: after.lighting.as_ref().map(|l| lince_scene::Lighting {
                ambient: l.ambient,
                exposure_ev100: l.exposure,
            }),
        });
    }
    if before.working_plane != after.working_plane
        || before.selection_depth != after.selection_depth
    {
        let defaults = View3d::default();
        ops.push(SceneOp::SetWorkspace {
            pid,
            value: WorkspaceValue::View3d(View3d {
                working_plane: after.working_plane.unwrap_or(defaults.working_plane),
                selection_depth: after.selection_depth.unwrap_or(defaults.selection_depth),
            }),
        });
    }
    if before.views != after.views {
        let raw = serde_json::to_string(&after.views).map_err(|e| e.to_string())?;
        if raw.len() > 65536 {
            return Err("Named workspace views exceed 64 KiB.".into());
        }
        ops.push(SceneOp::Setting {
            pid,
            key: VIEWS.into(),
            value: (!after.views.is_empty()).then(|| Value::Text(raw.into())),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_scene::{NewWorkspace, UndoHistory, Workspace};
    use nucleus::canvas::declaration::Definition;

    #[test]
    fn spatial_edits_can_be_undone_and_redone_without_losing_the_camera() {
        let mut scene = Scene::new();
        let pid = Pid::generate();
        scene
            .apply(&SceneOp::AddWorkspace(Box::new(NewWorkspace {
                workspace: Workspace::new(pid, "Scene", 0),
                settings: vec![],
            })))
            .unwrap();
        let def = Definition::parse(include_str!(
            "../../workspaces/Earth.sandbox/Workspace.lingua"
        ))
        .unwrap();
        let mut ops = vec![];
        let env = def.layout.environment;
        operations(pid, &Default::default(), &env, &mut ops).unwrap();
        for op in ops {
            scene.apply(&op).unwrap();
        }
        assert_eq!(capture(&scene, pid).unwrap(), env);
        let mut space = env.space.unwrap();
        let view = space.destinations[21].view.clone();
        let control = |key: &str, raw: String| SceneOp::Setting {
            pid,
            key: key.into(),
            value: Some(Value::Text(raw.into())),
        };
        let mut undo = UndoHistory::new();
        let mut redo = UndoHistory::new();
        space.records[0].quantity = 9;
        undo.apply(
            &mut scene,
            1,
            &control(KEY, serde_json::to_string(&space).unwrap()),
        )
        .unwrap();
        let mut frame = space.clone();
        frame.camera = Some(view.clone());
        scene
            .apply(&SceneOp::SetWorkspace {
                pid,
                value: WorkspaceValue::Cameras(crate::workspace::space::cameras(&frame)),
            })
            .unwrap();
        undo.apply(
            &mut scene,
            0,
            &control(
                crate::workspace::space::FRAME,
                serde_json::to_string(&(view.node, view.distance, view.selected, view.travel))
                    .unwrap(),
            ),
        )
        .unwrap();
        let check = |scene: &Scene, count: i64| {
            let space = capture(scene, pid).unwrap().space.unwrap();
            assert_eq!(space.records[0].quantity, count);
            assert_eq!(space.camera.as_ref(), Some(&view));
        };
        check(&scene, 9);
        assert!(
            undo.undo_into(&mut scene, &mut redo)
                .unwrap()
                .conflicts
                .is_empty()
        );
        check(&scene, 0);
        assert!(
            redo.undo_into(&mut scene, &mut undo)
                .unwrap()
                .conflicts
                .is_empty()
        );
        check(&scene, 9);
    }
}
