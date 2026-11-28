//! Saved placements and entry points for the space tools.
use crate::adapter::rows::Interner;
use crate::{
    adding::{NewItem, new_placement},
    saving::Settings,
    store,
};
use lince_content::{reactive::RtExt, vocab::ItemId, world::World};
use lince_scene::{Content, Pid, SceneOp, Text, Value};
use lince_tools_spaces::visibility::{
    Editor,
    model::{Data, Target},
};
use std::{
    rc::Rc,
    sync::{Arc, Mutex, PoisonError},
};

pub const SHADER: &str = "spaces.shader";
pub const SHADER_ENTRY: store::Entry = store::Entry {
    kind: SHADER,
    name: "Shader Castle",
    description: "Edit and preview the shader effects of a Record.",
    size: [920.0, 900.0],
    group: lince_tools_workspace::model::StoreGroup::Castles,
};
pub const CONFIGURATION: &str = "spaces.configuration";
pub const CELL_ENTRY: store::Entry = store::Entry {
    kind: CONFIGURATION,
    name: "Configuration",
    description: "Cell identity, discovery, storage and contacts.",
    size: [640.0, 600.0],
    group: lince_tools_workspace::model::StoreGroup::Sands,
};
pub const VISIBILITY: &str = "spaces.visibility";
const SIZE: [f32; 2] = [520.0, 540.0];
pub const ENTRY: store::Entry = store::Entry {
    kind: VISIBILITY,
    name: "Visibility Castle",
    description: "Review and edit who can access a Record, saved place or live location.",
    size: SIZE,
    group: lince_tools_workspace::model::StoreGroup::Castles,
};
pub const TOOLS: store::ToolKinds = store::ToolKinds {
    is_kind: |kind| matches!(kind, VISIBILITY | CONFIGURATION | SHADER),
    is_default: |_| false,
    declare,
    forget: |_, _| {},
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
    _: u8,
) -> bool {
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
            lince_tools_spaces::shader::Castle::new(
                w,
                item,
                raw,
                lince_tools_spaces::shader::Host {
                    preset: crate::adapter::spaces::shader::preset,
                    selected: crate::adapter::spaces::shader::selected,
                    preview: crate::adapter::spaces::shader::preview,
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
        let panel = w.within(kept, |w| {
            lince_tools_spaces::configuration::Panel::new(w, item)
        });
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

pub fn install(w: &mut World, uids: Arc<Mutex<Interner>>) {
    w.set_ext(Rc::new(lince_tool_hosts::VisibilityControls(Rc::new(
        move |w, parent, record| {
            let uid = uids
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .uid(record)
                .cloned();
            let Some(uid) = uid else {
                return;
            };
            lince_tools_spaces::visibility::record_controls(w, parent, uid.to_string(), |w, t| {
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
