use super::*;
use crate::store::Entry;
use lince_content::{reactive::RtExt, vocab::ItemId};
use lince_scene::{Content, NewPlacement, ZAt};
use lince_workspace::{
    Workspace,
    areas::{Areas, Outline, Spec},
    edit::Tab,
};

#[derive(Clone, Copy, Debug)]
enum Feature {
    Area,
    Component(Entry),
}

impl Feature {
    fn for_lesson(subject: &str) -> Option<Self> {
        Some(match subject {
            "area-sound" => Self::Area,
            "recorder" => Self::Component(crate::media::RECORDER_ENTRY),
            "learn-sync" => Self::Component(crate::sync::SYNC),
            "learn-organ" | "contacts" | "organ-sync" | "devices" | "mail" | "discovery" => {
                Self::Component(crate::fiote::ENTRY)
            }
            "access-control" => Self::Component(crate::fiote::ENTRY),
            "learn-transfer" | "transfer-automation" => Self::Component(crate::sync::TRANSFERS),
            "backup" => Self::Component(crate::spaces::components::CELL_ENTRY),
            _ => return None,
        })
    }

    fn placement(self, workspace: Pid, source: &Source,subject:&str) -> Result<SceneOp, String> {
        let (mut placement, area, mut settings) = match self {
            Self::Area => {
                let mut spec = Spec::new(Outline::Square);
                spec.name = "Practice sound Area".into();
                let size = [420., 360.];
                let mut p = crate::adding::new_placement(Content::Area, [0., 0.], size, &spec.name);
                p.summary.colour = 0;
                let area = crate::areas::record_of(p.pid, &spec, size);
                let mut settings = crate::areas::settings_of(&spec);
                settings.push(("area.sound.enabled".into(), Value::Bool(false)));
                (p, Some(area), settings)
            }
            Self::Component(entry) => {
                let p = crate::adding::new_placement(
                    Content::Native {
                        kind: entry.kind.into(),
                    },
                    [0., 0.],
                    entry.size,
                    entry.name,
                );
                let mut settings = crate::store::starting_settings(entry.kind);
                if entry.kind==crate::fiote::KIND{
                    settings.push(("fiote.open".into(),Value::Text(if subject=="access-control"{"roles"}else{"general"}.into())));
                }
                if entry.kind == crate::media::RECORDER_ENTRY.kind {
                    let recorder = lince_media_components::recorder::Settings {
                        selected: audio::SAMPLE.to_owned(),
                        ..Default::default()
                    };
                    settings.retain(|(key, _)| key.as_ref() != "media.recorder");
                    settings.push((
                        "media.recorder".into(),
                        Value::Text(
                            serde_json::to_string(&recorder)
                                .map_err(|e| e.to_string())?
                                .into(),
                        ),
                    ));
                }
                (p, None, settings)
            }
        };
        placement.workspace = workspace;
        settings.push((KEY.into(), Value::Text(source.clone())));
        Ok(SceneOp::AddPlacement(Box::new(NewPlacement {
            placement,
            area,
            settings,
            at: ZAt::Top,
        })))
    }

    fn declared(self, w: &World, stage: u8, source: &Source) -> Option<ItemId> {
        match self {
            Self::Area => w
                .ext::<Areas>()?
                .in_workspace(stage)
                .into_iter()
                .find(|e| {
                    w.cell_source(e.item) == Some(source)
                        && w.peek(e.spec)
                            .is_some_and(|s| s.name.as_ref() == "Practice sound Area")
                })
                .map(|e| e.item),
            Self::Component(entry) => w
                .ext::<crate::store::Placing>()?
                .sands
                .borrow()
                .iter()
                .find(|s| {
                    s.ws == stage
                        && s.entry.kind == entry.kind
                        && w.cell_source(s.item) == Some(source)
                })
                .map(|s| s.item),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Prepared {
    Queued,
    Mounted,
    Failed,
}

pub(super) fn needs_retry(w: &World, pid: Pid) -> bool {
    w.ext::<Local>()
        .is_some_and(|local| matches!(local.prepared.borrow().get(&pid), Some(Prepared::Failed)))
}

pub(crate) fn reconcile(
    w: &mut World,
    adder: &Adder,
    components: &Workspace,
    workspace: Pid,
    stage: u8,
    subject: &str,
    shown: bool,
) -> bool {
    let Some(feature) = Feature::for_lesson(subject) else {
        return false;
    };
    let Some(local) = w.ext::<Local>() else {
        return false;
    };
    if !ready(w, workspace) || !shown || crate::workspace::active(w) != Some(workspace) {
        return false;
    }
    let Some(source) = source(w, workspace) else {
        return false;
    };
    let state = local.prepared.borrow().get(&workspace).copied();
    if matches!(state, Some(Prepared::Mounted | Prepared::Failed)) {
        return false;
    }
    if let Some(item) = feature.declared(w, stage, &source) {
        local
            .prepared
            .borrow_mut()
            .insert(workspace, Prepared::Mounted);
        match feature {
            Feature::Area => {
                let areas = Areas::of(w);
                w.set(areas.chosen, Some(item));
                let panel = components.panel_state(w);
                w.set(panel.tab, Tab::Areas);
                components.set_edit_mode(w, true);
                w.set_edit_mode(true);
            }
            Feature::Component(_) => w.build_item(item),
        }
        return true;
    }
    if state.is_none() {
        let result = feature.placement(workspace, &source,subject).and_then(|op| {
            if adder.record(vec![op.clone()]) && adder.canvas_edits(vec![op], vec![]) {
                Ok(())
            } else {
                Err("The Stage closed while preparing the sample component.".into())
            }
        });
        if let Err(error) = result {
            local
                .prepared
                .borrow_mut()
                .insert(workspace, Prepared::Failed);
            crate::lesson::practice_failed(w, &source, error);
            return false;
        }
        local
            .prepared
            .borrow_mut()
            .insert(workspace, Prepared::Queued);
    }
    false
}
