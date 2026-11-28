//! "Touch and tablets": for each touch screen or tablet, the output it is mapped to, its
//! calibration and its tool buttons, by the device's identity.

use crate::model::{Change, Section};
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
        ui::text(w, parent, form, 0, "Device identity (its name, then vendor:product)", 320.0, 1024);
    }
    ui::text(w, parent, form, 1, "Output (connector name; empty: its own output)", 160.0, 256);
    ui::text(w, parent, form, 2, "Calibration (a b c d e f; empty: none)", 320.0, 128);
    ui::text(w, parent, form, 3, "Tool buttons (from=to, …; Linux button codes 256–351)", 320.0, 256);
}

/// One device's saved preference with its editor.
fn device(w: &mut World, parent: NodeIdx, sh: &Rc<Shared>, key: &Arc<str>) -> NodeIdx {
    let col = look::column(w, parent, 4.0);
    let Some(kept) = sh.tablets.get(key) else { return col };
    let saved = kept.saved;
    look::value_label(w, col, LayoutStyle::default().w(Sizing::Fill(1.0)), SMALL, INK, &format!("Preference of {key}"), move |w| w.with(saved, |t| Arc::from(t.summary())));
    fields(w, col, &kept.form, false);
    let send = sh.clone();
    let row = ui::actions(w, col, &kept, sh.status[Section::Tablets.index()], &format!("preference of {key}"), move |w, v| send.send(w, Change::Tablet(v)));
    let (send, identity) = (sh.clone(), key.to_string());
    look::button(w, row, &format!("Forget {key}"), move |w| send.send(w, Change::ForgetTablet(identity.clone())));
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
        ui::note(w, body, "A preference belongs to a device by its identity: its name followed by its vendor and product ids (Wacom One 056a:037a). Two devices of one model share a preference. The calibration is libinput's matrix on the device's 0–1 coordinates: x' = a·x + b·y + c, y' = d·x + e·y + f.");
        look::value_label(w, body, LayoutStyle::default().w(Sizing::Fill(1.0)), SMALL, look::MUTED, "Touch and tablet availability", move |w| {
            Arc::from(if w.get(notes).physical {
                "Preferences apply at once to the devices of this session. The list of connected devices is not available yet: name a device by its identity."
            } else {
                "This window host reads no touch screen or tablet of its own. Saved preferences apply in a physical Park session. The list of connected devices is not available yet."
            })
        });
        let list = look::column(w, body, 8.0);
        let (listed, built) = (s.clone(), s.clone());
        look::keyed(w, list, move |w| w.get(listed.tablets.keys), move |w, p, key: &Arc<str>| device(w, p, &built, key));
        look::label(w, body, BODY, INK, "Add a device");
        fields(w, body, &s.new_tablet.form, true);
        let send = s.clone();
        ui::actions(w, body, &s.new_tablet, s.status[Section::Tablets.index()], "new device preference", move |w, v| send.send(w, Change::Tablet(v)));
    })
}
