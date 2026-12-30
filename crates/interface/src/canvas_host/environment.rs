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
            key: crate::workspace::space::CAMERA.into(),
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
