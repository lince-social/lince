//! Only the real panel and its Content handlers are mounted. No physical
//! service, adapter token, media, clipboard or provider is installed.
use super::*;
use crate::adding::{NewItem, new_placement};
use crate::canvas_host::physical;
use lince_content::{rows::Role, vocab::Lod};
use lince_scene::{Content, Text};

#[test]
fn physical_credentials_capture_and_external_requests_stay_with_the_operator() {
    const ITEM: ItemId = 392;
    let (content, block) =
        headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
    let mut stage = StageDouble::new(content, block, [1340., 2520.]);
    install(stage.w());
    let panel = NewItem {
        placement: new_placement(
            Content::Native {
                kind: Text::from(physical::ENTRY.kind),
            },
            [0., 0.],
            physical::ENTRY.size,
            physical::ENTRY.name,
        ),
        area: None,
        settings: vec![],
    };
    assert!(physical::declare(stage.w(), ITEM, &panel));
    stage.place(ITEM, [0., 0.], [1300., 2480.], Lod::Live);
    stage.attach();
    stage.pump();

    let mut protected = Vec::new();
    for name in [
        "Register calibration",
        "Connect",
        "Enable capture",
        "Allow selected Sands in captures",
        "Keep selected Sands private",
        "Assign selected placements",
        "Check working surface",
        "Preview calibration pattern",
        "Open projector output",
        "Calibrate projector output",
        "Capture one frame",
        "Start local hardware adapter",
        "Copy adapter descriptor",
        "Show assigned surface preview",
        "Ask Fiote",
        "Ask with captured frame",
        "Undo last physical edit",
    ] {
        let node = stage
            .find(Role::Button, name)
            .unwrap_or_else(|| panic!("Missing {name}"));
        protected.push((node, name, "activate", Value::Null));
    }
    for name in [
        "Calibration JSON",
        "Device ID",
        "Surface ID",
        "Camera index",
        "Surface x y mm, projector x y px, camera x y px",
        "Allowed errors in px and mm",
        "Fiote conversation UID",
        "Request",
        "Physical request ID",
    ] {
        let node = stage
            .find(Role::TextInput, name)
            .unwrap_or_else(|| panic!("Missing {name}"));
        protected.push((node, name, "replace", json!({"text":"substituted"})));
    }
    let w = stage.w();
    let uid = subject(w, ITEM).unwrap();
    // Obtain a real formerly valid path and guard before restoring all the
    // markers. In particular, Connect and Disconnect share a declaration.
    let mut restore = Vec::new();
    for (node, name, ..) in &protected {
        let key = w
            .rows
            .part_keys
            .remove(node)
            .unwrap_or_else(|| panic!("Unprotected {name}"));
        assert_eq!(key.as_ref(), "geist-authority");
        restore.push((*node, key));
    }
    let old = control::catalog(w, ITEM).unwrap();
    let mut stale = Vec::new();
    for (node, name, member, args) in protected {
        let part = old.iter().find(|p| p.node == node).unwrap().path.clone();
        let call = Call {
            subject: uid.clone(),
            part,
            ..desktop(member, args)
        };
        let offer = handle(w, Intent::Check(call.clone()), true).unwrap();
        stale.push((node, name, call, offer["guard"].clone()));
    }
    for (node, key) in restore {
        w.rows.part_keys.insert(node, key);
    }
    let visible = control::catalog(w, ITEM).unwrap();
    for (node, name, call, guard) in stale {
        assert!(visible.iter().all(|part| part.node != node), "{name}");
        for member in ["control", "event"] {
            let read = Call {
                member: member.into(),
                args: Value::Null,
                ..call.clone()
            };
            assert!(handle(w, Intent::Read(read), true).is_err(), "{name}");
        }
        assert!(
            handle(w, Intent::Check(call.clone()), true).is_err(),
            "{name}"
        );
        assert!(handle(w, apply(&call, guard), true).is_err(), "{name}");
        // Neither a scroll container nor a row may forward delegated input
        // into one of its protected descendants.
        let mut parent = node;
        while parent != w.items[&ITEM].root {
            parent = w.rows.parent[parent as usize];
            if let Some(h) = w.rows.handlers.get(&parent) {
                assert!(
                    h.click.is_none()
                        && h.press.is_none()
                        && h.held.is_none()
                        && h.key.is_none()
                        && h.key_mods.is_none()
                        && h.key_release.is_none()
                        && h.text.is_none()
                        && h.paste.is_none(),
                    "{name}"
                );
            }
        }
    }
    for name in [
        "Refresh",
        "Disconnect",
        "Disable capture",
        "Stop adapters",
        "Close projector output",
        "Blank surfaces",
        "Cancel request",
        "Dismiss result",
    ] {
        let node = stage.find(Role::Button, name).unwrap();
        let part = visible
            .iter()
            .find(|p| p.node == node)
            .unwrap()
            .path
            .clone();
        let call = Call {
            subject: uid.clone(),
            part,
            ..desktop("activate", Value::Null)
        };
        let check = handle(stage.w(), Intent::Check(call), true).unwrap();
        assert_eq!(check["review"], true, "{name}");
    }
}
