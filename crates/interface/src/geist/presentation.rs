//! The Stage remains responsible for placement, display and window lifecycle.
use super::*;
use lince_wire::{
    Placed, WindowId,
    screen::{CameraOp, ScreenPin, Visible},
};
use std::{cell::RefCell, collections::BTreeMap};

#[derive(Default)]
pub(super) struct Windows(RefCell<BTreeMap<WindowId, Pid>>);
pub(crate) fn windows_changed(w: &World, windows: &[(WindowId, Arc<str>)]) {
    let Some(ids) = w.ext::<Windows>() else {
        return;
    };
    let mut ids = ids.0.borrow_mut();
    ids.retain(|id, _| windows.iter().any(|r| r.0 == *id));
    for (id, _) in windows {
        ids.entry(*id).or_insert_with(Pid::generate);
    }
}

pub(super) fn uid(w: &World, id: WindowId) -> Option<String> {
    w.ext::<Windows>()?
        .0
        .borrow()
        .get(&id)
        .map(|p| format!("window/{}", p.ulid()))
}

fn window(w: &World, key: &str) -> Result<WindowId, String> {
    let pid = key
        .strip_prefix("window/")
        .and_then(Pid::from_ulid)
        .ok_or("Select a live window")?;
    w.ext::<Windows>()
        .ok_or("No window registry")?
        .0
        .borrow()
        .iter()
        .find_map(|(id, p)| (*p == pid).then_some(*id))
        .ok_or("Window closed or replaced".into())
}

fn placed(w: &World, key: &str) -> Result<Placed, String> {
    if key.starts_with("window/") {
        window(w, key).map(Placed::Window)
    } else {
        item(w, key).map(Placed::Item)
    }
}

pub(super) fn list(w: &World) -> Result<Vec<Value>, String> {
    let m = workspace::model(w)?;
    let selected = w.peek(m.selection_windows).unwrap_or_default();
    let stalled = w.peek(m.not_responding).unwrap_or_default();
    let shared = w.peek(m.shared_windows).unwrap_or_default();
    Ok(w.peek(m.windows).unwrap_or_default().into_iter().filter_map(|(id,title)|{
        let key=uid(w,id)?;
        Some(json!({"uid":key,"title":title,"selected":selected.contains(&id),"responding":!stalled.contains(&id),
            "guests":shared.iter().find(|row|row.0==id).map(|row|row.1)}))
    }).collect())
}

pub(super) fn inspect(w: &World, key: &str) -> Result<Value, String> {
    window(w, key)?;
    list(w)?
        .into_iter()
        .find(|v| v["uid"] == key)
        .ok_or("Window closed".into())
}

#[derive(schemars::JsonSchema, serde::Deserialize)]
#[serde(
    tag = "op",
    content = "args",
    rename_all = "kebab-case",
    deny_unknown_fields
)]
enum Operation {
    Activate,
    Close,
    Mount {
        turn: Option<i8>,
    },
    Tile {
        members: Vec<String>,
    },
    Show {
        visible: bool,
    },
    Pin {
        anchor: [f32; 2],
        offset: [f32; 2],
        scale: f32,
    },
    Unpin,
    PinToWindow {
        window: String,
        anchor: [f32; 2],
        offset: [f32; 2],
    },
    Layer {
        index: u8,
    },
    Edit {
        on: bool,
    },
    Recenter,
    Zoom {
        factor: f64,
    },
    ZoomTo {
        value: f64,
    },
    ResetZoom,
    BringHere,
    Frame {
        rect: [f64; 4],
        margin: f64,
        max_zoom: f64,
    },
}

pub(super) fn describe() -> Value {
    json!(schemars::schema_for!(Operation))
}

pub(super) fn invoke(w: &mut World, call: &Call, apply: bool) -> Result<Value, String> {
    if w.gated() || w.has_live_modal() {
        return Err("Complete the modal interaction first".into());
    }
    let mut v = json!({"op":call.member.trim_start_matches("presentation/")});
    if !call.args.is_null() {
        v["args"] = call.args.clone();
    }
    let op: Operation = serde_json::from_value(v).map_err(|e| e.to_string())?;
    let subject = &call.subject;
    let review = matches!(
        op,
        Operation::Close | Operation::BringHere | Operation::Mount { .. } | Operation::Show { .. }
    );
    use Operation::*;
    match op {
        Activate => {
            let target = placed(w, subject)?;
            if apply {
                w.activate(target);
            }
        }
        Close => {
            let id = window(w, subject)?;
            if apply {
                w.close_windows(vec![id]);
            }
        }
        Mount { turn } => {
            let id = window(w, subject)?;
            if apply {
                w.mount_window(id, turn);
            }
        }
        Tile { members } => {
            let target = placed(w, subject)?;
            if members.len() > 4096 || members.is_empty() {
                return Err("Choose members to join".into());
            }
            let items = members
                .iter()
                .map(|s| placed(w, s))
                .collect::<Result<Vec<_>, _>>()?;
            if apply {
                w.join_tile(items, target);
            }
        }
        Edit { on } => {
            if apply {
                w.set_edit_mode(on);
            }
        }
        command => {
            let id = item(w, subject)?;
            let camera = match command {
                Show { visible } => {
                    if apply {
                        w.set_visible(id, Visible::Shown(visible));
                    }
                    None
                }
                Pin {
                    anchor,
                    offset,
                    scale,
                } => {
                    let pin = ScreenPin {
                        anchor,
                        offset,
                        scale,
                    };
                    if !pin.is_valid() {
                        return Err("Invalid pin".into());
                    }
                    if apply {
                        w.pin(id, Some(pin));
                    }
                    None
                }
                Unpin => {
                    if apply {
                        w.pin(id, None);
                    }
                    None
                }
                PinToWindow {
                    window: key,
                    anchor,
                    offset,
                } => {
                    let anchor_box = ScreenPin {
                        anchor,
                        offset,
                        scale: 1.,
                    };
                    if !anchor_box.is_valid() {
                        return Err("Invalid anchor".into());
                    }
                    let window = window(w, &key)?;
                    if apply {
                        w.pin_to_window(id, window, anchor, offset);
                    }
                    None
                }
                Layer { index } if index <= lince_wire::screen::layer::TUTORIAL => {
                    if apply {
                        w.set_layer(id, index);
                    }
                    None
                }
                Recenter => Some(CameraOp::Recenter),
                Zoom { factor } if factor.is_finite() && factor > 0. => {
                    Some(CameraOp::Zoom(factor))
                }
                ZoomTo { value } if (0.0001..=3.).contains(&value) => Some(CameraOp::ZoomTo(value)),
                ResetZoom => Some(CameraOp::ResetZoom),
                BringHere => Some(CameraOp::BringHere),
                Frame {
                    rect,
                    margin,
                    max_zoom,
                } if rect.iter().all(|n| n.is_finite())
                    && rect[2] > 0.
                    && rect[3] > 0.
                    && margin >= 0.
                    && (0.0001..=3.).contains(&max_zoom) =>
                {
                    Some(CameraOp::Frame {
                        rect,
                        margin,
                        max_zoom,
                    })
                }
                _ => return Err("Placement or camera parameters out of range".into()),
            };
            if let Some(c) = camera
                && apply
            {
                w.camera(id, c);
            }
        }
    }
    Ok(json!({"review":review,"queued":apply,"guard":subject}))
}
