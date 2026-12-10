//! Media placements and the process-wide devices available to the workspace.
pub(crate) mod areas;
mod calls;
pub(crate) mod capture;
pub(crate) mod credential;
pub(crate) mod devices;
pub(crate) mod embedded;
pub(crate) mod guests;
pub(crate) mod hand;
pub(crate) mod model;

use crate::store;
use lince_content::{reactive::RtExt, vocab::ItemId, world::World};
use lince_scene::{Pid, SceneOp, Text, Value};
use lince_workspace::model::StoreGroup;
use std::{rc::Rc, sync::Arc};

const PREVIEW: &str = "media.preview";
pub const PREVIEW_ENTRY: store::Entry = store::Entry {
    kind: PREVIEW,
    name: "Local media test",
    description: "Preview microphones, speakers, cameras and screen sharing.",
    size: [680., 740.],
    group: StoreGroup::Sands,
};
const VIDEO: &str = "media.video";
pub const VIDEO_ENTRY: store::Entry = store::Entry {
    kind: VIDEO,
    name: "Video Castle",
    description: "Play a file or follow a live Signal.",
    size: [520., 540.],
    group: StoreGroup::Castles,
};
const RECORDER: &str = "media.recorder";
pub const RECORDER_ENTRY: store::Entry = store::Entry {
    kind: RECORDER,
    name: "Recorder Castle",
    description: "Record sounds and shape the selected take with Track FX.",
    size: [680., 800.],
    group: StoreGroup::Castles,
};

pub const COMPONENTS: store::ComponentKinds = store::ComponentKinds {
    is_kind: |kind| {
        matches!(
            kind,
            RECORDER | VIDEO | PREVIEW | hand::KIND | embedded::KIND
        )
    },
    is_default: |_| false,
    declare,
    forget: |_, _| {},
    starting: |_| vec![],
    seeded: "media.seeded",
    seed_ops: |pid, _| {
        vec![SceneOp::Setting {
            pid,
            key: "media.seeded".into(),
            value: Some(Value::Bool(true)),
        }]
    },
};

fn declare(
    w: &mut World,
    item: ItemId,
    kind: &str,
    title: &str,
    saved: &[(Text, Value)],
    pid: Pid,
    _: u8,
) -> bool {
    if kind == hand::KIND {
        hand::declare(w, item, title);
        return true;
    }
    if kind == embedded::KIND {
        let json = saved.iter().find_map(|(k, v)| {
            if k.as_ref() == embedded::KIND {
                if let Value::Text(t) = v {
                    Some(t.clone())
                } else {
                    None
                }
            } else {
                None
            }
        });
        w.add_item(
            item,
            title,
            Rc::new(move |w, _, parent| {
                if let Some(r) = json.as_ref() {
                    embedded::show(w, parent, r);
                }
            }),
        );
        return true;
    }
    if kind == PREVIEW {
        calls::declare(w, item, title);
        return true;
    }
    if kind == VIDEO {
        let state = saved
            .iter()
            .find_map(|(k, v)| match v {
                Value::Text(json) if k.as_ref() == VIDEO => serde_json::from_str(json).ok(),
                _ => None,
            })
            .unwrap_or_default();
        let scope = w.kept_scope(item);
        let panel = w.within(scope, |w| {
            lince_media_components::video::Panel::new(w, item, state)
        });
        w.add_item(item, title, panel.builder());
        crate::saving::watch(
            w,
            item,
            pid,
            saved,
            Rc::new(move |w, _| {
                serde_json::to_string(&w.get(panel.settings))
                    .ok()
                    .into_iter()
                    .map(|s| (VIDEO.into(), Value::Text(s.into())))
                    .collect()
            }),
        );
        return true;
    }
    if kind != RECORDER {
        return false;
    }
    let state = saved
        .iter()
        .find_map(|(k, v)| match v {
            Value::Text(json) if k.as_ref() == "media.recorder" => serde_json::from_str(json).ok(),
            _ => None,
        })
        .unwrap_or_default();
    let scope = w.kept_scope(item);
    let panel = w.within(scope, |w| {
        lince_media_components::recorder::Panel::new(w, item, state)
    });
    w.add_item(item, title, panel.builder());
    crate::saving::watch(
        w,
        item,
        pid,
        saved,
        Rc::new(move |w, _| {
            serde_json::to_string(&w.get(panel.settings))
                .ok()
                .into_iter()
                .map(|s| ("media.recorder".into(), Value::Text(s.into())))
                .collect()
        }),
    );
    true
}

pub fn install(w: &mut World, records: Arc<std::sync::Mutex<crate::adapter::rows::Interner>>) {
    areas::install(w);
    capture::install(w);
    calls::install(w);
    w.set_ext(Rc::new(lince_component_hosts::EmbeddedResource(Rc::new(
        embedded::show,
    ))));
    w.set_ext(Rc::new(lince_component_hosts::Dictation(Rc::new(
        lince_media_components::speech::controls,
    ))));
    w.set_ext(Rc::new(lince_media_components::speech::Credential(
        Rc::new(credential::put),
    )));
    w.set_ext(Rc::new(lince_component_hosts::MediaPreview(Rc::new(
        |w, item, node, source| {
            lince_media_components::video::Panel::attachment(w, item, node, source.to_owned());
        },
    ))));
    let event =
        w.rt.event_name(lince_life::karma::firmware::OPEN_SIGNAL_VIDEO);
    let root = w.rt.root();
    w.within(root, |w| {
        w.listen(event, move |w, msg| {
            let Some(id) = msg.payload.downcast_ref::<u64>() else {
                return;
            };
            let ids = records
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let Some(uid) = ids.uid(*id) else { return };
            let state = lince_media_components::video::Settings {
                source: uid.to_string(),
                ..Default::default()
            };
            let mut settings = vec![(
                VIDEO.into(),
                Value::Text(serde_json::to_string(&state).unwrap_or_default().into()),
            )];
            if let Some(source) = ids.source(*id) {
                settings.push((crate::practice::KEY.into(), Value::Text(source.clone())));
            }
            drop(ids);
            crate::store::add(
                w,
                vec![crate::adding::NewItem {
                    placement: crate::adding::new_placement(
                        lince_scene::Content::Native { kind: VIDEO.into() },
                        [0., 0.],
                        VIDEO_ENTRY.size,
                        "Video Castle",
                    ),
                    area: None,
                    settings,
                }],
            );
        })
    });
    lince_av::process::set_command_hook(lince_stage::gpu::driver_env::remove_from);
    w.set_ext(Rc::new(lince_component_hosts::SoundCue(Rc::new(
        |_, cue| {
            let clip = lince_av::audio::Clip {
                samples: cue.samples.clone(),
                rate: cue.rate,
            };
            devices::audio()?
                .mixer()
                .play(clip, cue.gain, None)
                .map(|_| ())
                .map_err(|e| Arc::from(e.to_string()))
        },
    ))));
}
