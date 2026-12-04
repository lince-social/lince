//! "Touch and tablets": for each touch screen or tablet, the output it is mapped to, its
//! calibration and its tool buttons, by the device's identity.

use crate::model::{Change, Device, Section, Setting, Tablet};
use crate::state::{Form, Shared};
use crate::ui;
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::look::{self, BODY, INK, SMALL};
use std::rc::Rc;
use std::sync::Arc;

fn fields(w: &mut World, parent: NodeIdx, form: &Form, new: bool) {
    if new {
        ui::text(
            w,
            parent,
            form,
            0,
            "Device identity (its name, then vendor:product)",
            320.0,
            1024,
        );
    }
    ui::text(
        w,
        parent,
        form,
        1,
        "Output (connector name; empty: its own output)",
        160.0,
        256,
    );
    ui::text(
        w,
        parent,
        form,
        2,
        "Calibration (a b c d e f; empty: none)",
        320.0,
        128,
    );
    ui::text(
        w,
        parent,
        form,
        3,
        "Tool buttons (from=to, …; Linux button codes 256–351)",
        320.0,
        256,
    );
}

/// One device's saved preference with its editor.
fn device(w: &mut World, parent: NodeIdx, sh: &Rc<Shared>, key: &Arc<str>) -> NodeIdx {
    let col = look::column(w, parent, 4.0);
    let Some(kept) = sh.tablets.get(key) else {
        return col;
    };
    let saved = kept.saved;
    look::value_label(
        w,
        col,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        SMALL,
        INK,
        &format!("Preference of {key}"),
        move |w| w.with(saved, |t| Arc::from(t.summary())),
    );
    fields(w, col, &kept.form, false);
    let send = sh.clone();
    let row = ui::actions(
        w,
        col,
        &kept,
        sh.status[Section::Tablets.index()],
        &format!("preference of {key}"),
        move |w, v| send.send(w, Change::Tablet(v)),
    );
    let (send, identity) = (sh.clone(), key.to_string());
    look::button(w, row, &format!("Forget {key}"), move |w| {
        send.send(w, Change::ForgetTablet(identity.clone()))
    });
    col
}

/// A connected device: what it is and the mapping that applies to it now — its saved preference,
/// or the host's own mapping when it has none — and a way to start a preference from its
/// identity.
fn connected_device(w: &mut World, parent: NodeIdx, sh: &Rc<Shared>, d: &Device) -> NodeIdx {
    let col = look::column(w, parent, 2.0);
    let (keys, s, shown) = (sh.tablets.keys, sh.clone(), d.clone());
    look::value_label(
        w,
        col,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        SMALL,
        INK,
        &format!("Connected device {}", d.identity),
        move |w| {
            let _ = w.with(keys, Vec::len);
            let effective = match s.tablets.get(&shown.identity) {
                Some(kept) => w.with(kept.saved, Tablet::summary),
                None => format!(
                    "{} (no saved preference)",
                    Tablet {
                        device: shown.identity.to_string(),
                        ..Tablet::default()
                    }
                    .summary()
                ),
            };
            Arc::from(format!("Connected {} · {effective}", shown.kind()))
        },
    );
    let (s, identity) = (sh.clone(), d.identity.clone());
    look::button(
        w,
        col,
        &format!("Write a preference for {}", d.identity),
        move |w| {
            s.new_tablet.form.load(
                w,
                &Tablet {
                    device: identity.to_string(),
                    ..Tablet::default()
                }
                .draft(),
            );
            s.say(w, Section::Tablets, "The device's identity is in “Add a device” below: choose its output, calibration or tool buttons, then save.");
        },
    );
    col
}

pub fn tablets(w: &mut World, parent: NodeIdx, sh: &Rc<Shared>) -> NodeIdx {
    let (keys, notes) = (sh.tablets.keys, sh.notes);
    let s = sh.clone();
    let summary = move |w: &mut World| {
        Arc::from(match w.with(keys, Vec::len) {
            0 => "No touch screen or tablet has a saved preference.".to_string(),
            1 => "1 device has a saved preference.".to_string(),
            n => format!("{n} devices have saved preferences."),
        })
    };
    ui::section(w, parent, sh, Section::Tablets, summary, move |w, body| {
        ui::note(
            w,
            body,
            "A preference belongs to a device by its identity: its name followed by its vendor and product ids (Wacom One 056a:037a). Two devices of one model share a preference. The calibration is libinput's matrix on the device's 0–1 coordinates: x' = a·x + b·y + c, y' = d·x + e·y + f.",
        );
        let devices = s.devices;
        look::value_label(
            w,
            body,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            SMALL,
            look::MUTED,
            "Touch and tablet availability",
            move |w| {
                let connected = w.with(devices, |d| d.as_ref().map(Vec::len));
                Arc::from(match (w.get(notes).physical, connected) {
                (true, Some(0)) => "Preferences apply at once to the devices of this session. No touch screen or tablet is connected now; saved preferences are kept.".to_string(),
                (true, Some(1)) => "Preferences apply at once to the devices of this session. 1 touch screen or tablet is connected.".to_string(),
                (true, Some(n)) => format!("Preferences apply at once to the devices of this session. {n} touch screens and tablets are connected."),
                (true, None) => "Preferences apply at once to the devices of this session. The list of connected devices is not available: name a device by its identity.".to_string(),
                (false, _) => "This window host reads no touch screen or tablet of its own: they belong to the desktop that shows the window. Saved preferences apply in a physical Park session.".to_string(),
            })
            },
        );
        let connected = look::column(w, body, 4.0);
        let built = s.clone();
        look::keyed(
            w,
            connected,
            move |w| w.get(devices).unwrap_or_default(),
            move |w, p, d: &Device| connected_device(w, p, &built, d),
        );
        let refresh = s.clone();
        look::button(w, body, "Refresh connected devices", move |w| {
            refresh.send(w, Change::Reload)
        });
        let list = look::column(w, body, 8.0);
        let (listed, built) = (s.clone(), s.clone());
        look::keyed(
            w,
            list,
            move |w| w.get(listed.tablets.keys),
            move |w, p, key: &Arc<str>| device(w, p, &built, key),
        );
        look::label(w, body, BODY, INK, "Add a device");
        fields(w, body, &s.new_tablet.form, true);
        let send = s.clone();
        let row = ui::actions(
            w,
            body,
            &s.new_tablet,
            s.status[Section::Tablets.index()],
            "new device preference",
            move |w, v| send.send(w, Change::Tablet(v)),
        );
        let kept = s.clone();
        ui::reload(
            w,
            row,
            &s,
            Section::Tablets,
            "Reload saved file / discard draft",
            move |w| {
                kept.new_tablet.cancel(w);
                kept.tablets.cancel(w);
            },
        );
    })
}
