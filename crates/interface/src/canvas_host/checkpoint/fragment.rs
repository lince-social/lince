use super::super::{View, apply, factories, snapshot};
use super::{Definition, api, capture};
use crate::{
    castles::{self, Castle},
    sands,
};
use lince_components::castles::{MAX_ITEMS, check_name};
use lince_scene::{Content, Pid, Scene, SceneOp, Workspace};

fn check(definition: &Definition) -> Result<(), String> {
    definition.check_transfer()?;
    let layout = &definition.layout;
    if !(1..=MAX_ITEMS).contains(&layout.items.len())
        || !layout.environment.is_empty()
        || layout.tiling.is_some()
        || !layout.themes.is_empty()
        || layout.theme.is_some()
        || !layout.tokens.is_empty()
        || layout.items.iter().any(|item| {
            !matches!(
                item.kind.as_str(),
                "square" | "text-sand" | "editable-sand" | "note" | "composition" | "text"
            ) || item.requires_owner
                || !item.bindings.is_empty()
                || item.parts.is_some()
                || item.metadata.room.is_some()
                || item.metadata.room_member.is_some()
                || item.metadata.light.is_some()
                || item.metadata.material.is_some()
                || item.metadata.binding.is_some()
                || !item.metadata.paint.is_empty()
        })
    {
        return Err("This Castle needs its original state owner.".into());
    }
    Ok(())
}

pub(crate) fn encode(scene: &Scene) -> Option<Vec<u8>> {
    if scene
        .groups
        .values()
        .any(|g| g.parent.is_some() || g.orientation.is_some() || g.name.is_some())
        || scene.placements.values().any(|p| {
            !matches!(&p.content,Content::Native{kind}
                if matches!(kind.as_ref(),sands::SQUARE|sands::TEXT|sands::EDITABLE|"composition")
                || (kind.as_ref() == super::super::balloon::KIND
                    && crate::store::restorable_interaction(scene, p.pid)))
                || scene.settings_of(p.pid).any(|(key, _)| {
                    !matches!(
                        key.as_ref(),
                        sands::key::AREAS
                            | sands::key::NAME
                            | sands::key::LOCAL_TARGET
                            | sands::key::TOGGLES
                            | sands::key::HOVER
                            | sands::key::EVENT
                            | crate::theme::ITEM_KEY
                            | crate::store::COMPOSITION_BODY
                            | super::super::SAVED_ID
                            | super::super::COMPONENT
                            | super::super::METADATA
                    )
                })
        })
    {
        return None;
    }
    let (_, _, mut definition) = capture::changed(scene, |_| true).ok()?.pop()?;
    if definition.layout.items.len() != scene.placements.len() {
        return None;
    }
    definition.layout.physics = false;
    definition.layout.rules.paused = true;
    check(&definition).ok()?;
    definition.copy(&nucleus::new_uid("request")).ok()?;
    let source = definition.render().ok()?;
    (source.len() <= api::MAX_BYTES).then(|| source.into_bytes())
}

pub(crate) fn decode(bytes: &[u8]) -> Result<Castle, String> {
    if bytes.len() > api::MAX_BYTES {
        return Err("Choose a Castle under 256 KiB.".into());
    }
    let source = std::str::from_utf8(bytes).map_err(|_| "Unreadable Castle source.")?;
    let definition = Definition::parse(source)?;
    check(&definition)?;
    let name = check_name(&definition.name).map_err(String::from)?;
    let mut scene = Scene::new();
    let (ops, ids) = workspace_plan(&mut scene, &definition)?;
    for op in ops {
        scene.apply(&op).map_err(|e| e.to_string())?;
    }
    if ids.len() != definition.layout.items.len() {
        return Err("Castle contents changed.".into());
    }
    let scene = castles::capture(&scene, &ids, &name)?.scene;
    scene.check().map_err(|e| e.to_string())?;
    Ok(Castle { name, scene })
}

pub(crate) fn workspace_plan(
    scene: &mut Scene,
    definition: &Definition,
) -> Result<(Vec<SceneOp>, Vec<Pid>), String> {
    let home = Pid::generate();
    scene
        .workspaces
        .insert(home, Workspace::new(home, "Library", 0));
    let mut index = snapshot::Index::new(scene)?;
    let view = View {
        output: 0,
        active: Some(home),
        selected: Default::default(),
        locked: false,
    };
    let initial = snapshot::capture(scene, &index, &view)?;
    let mut state = api::State::new(initial.clone(), factories::registry())?;
    let request_id = nucleus::new_uid("request");
    let mutation = definition.copy(&request_id)?;
    state.handle(&api::Request::Mutate {
        request_id,
        expected_revision: 0,
        mutation,
    })?;
    let changes = apply::plan(scene, &mut index, &initial, &state.snapshot)?;
    let ids = state
        .snapshot
        .placements
        .iter()
        .map(|p| index.items[&p.id])
        .collect::<Vec<_>>();
    Ok((changes.ops, ids))
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_scene::{NewPlacement, Placement, SceneOp, Value, WorldPos, ZAt};

    #[test]
    fn passive_compositions_survive_reopening_and_repacking_with_their_original_contents() {
        let mut scene = Scene::new();
        let home = Pid::generate();
        scene
            .workspaces
            .insert(home, Workspace::new(home, "Desk", 0));
        let item = Pid::generate();
        scene
            .apply(&SceneOp::AddPlacement(Box::new(NewPlacement {
                placement: Placement::new(
                    item,
                    home,
                    Content::Native {
                        kind: "composition".into(),
                    },
                    WorldPos::ORIGIN,
                    [1000., 900.],
                ),
                settings: crate::store::starting_settings("composition"),
                area: None,
                at: ZAt::Top,
            })))
            .unwrap();
        let original = castles::capture(&scene, &[item], "Room").unwrap();
        let mut restored = decode(&encode(&original.scene).unwrap()).unwrap().scene;
        let ws = *restored.workspaces.keys().next().unwrap();
        let loaded = crate::store::restorable(&restored, ws, Pid::NIL);
        assert_eq!(loaded.len(), 1);
        let pid = loaded[0].placement.pid;
        let body = (pid, crate::store::COMPOSITION_BODY.into());
        assert_eq!(
            restored.settings[&body],
            Value::Text(crate::store::starter_composition().as_ref().into())
        );
        let copy = decode(&encode(&restored).unwrap()).unwrap();
        let copy_ws = *copy.scene.workspaces.keys().next().unwrap();
        assert_eq!(
            crate::store::restorable(&copy.scene, copy_ws, Pid::NIL).len(),
            1
        );
        restored
            .settings
            .insert((pid, "backend.slot".into()), Value::Text("private".into()));
        assert!(crate::store::restorable(&restored, ws, Pid::NIL).is_empty());
        restored.settings.remove(&(pid, "backend.slot".into()));
        let other =
            crate::store::starter_composition().replace("A new composition", "Other content");
        restored.settings.insert(body, Value::Text(other.into()));
        assert!(crate::store::restorable(&restored, ws, Pid::NIL).is_empty());
        assert!(encode(&restored).is_none());
    }
}
