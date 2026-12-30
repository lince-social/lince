use super::*;

#[derive(Serialize, Deserialize, Clone, Default, PartialEq)]
#[serde(default)]
pub(super) struct Builder {
    title: String,
    bound: bool,
    teal: bool,
    saved: Option<Revision>,
    street: Option<Revision>,
    porch: Option<Revision>,
    power: [bool; 2],
    last: String,
    count: u16,
    thread: bool,
    patch: bool,
    allowed: bool,
    report: String,
    narrow: bool,
    room: bool,
    table: bool,
    calibrated: bool,
    drag: bool,
    covered: bool,
    pos: u8,
    conflict: bool,
    lingua: bool,
}
#[derive(Serialize, Deserialize, Clone, PartialEq)]
struct Revision {
    name: String,
    teal: bool,
    id: u16,
}
impl Builder {
    fn save(&mut self) {
        if !self.bound {
            self.last = "Bind a target before saving.".into();
            return;
        }
        self.saved = Some(Revision {
            name: self.title.chars().take(24).collect(),
            teal: self.teal,
            id: self.saved.as_ref().map_or(1, |r| r.id.saturating_add(1)),
        });
        self.last = "Saved a reusable control. Choose both targets.".into();
    }
    fn pair(&mut self) {
        let Some(def) = self.saved.clone() else {
            self.last = "Save a revision first.".into();
            return;
        };
        self.porch = Some(def.clone());
        self.street = Some(def);
        self.last = "Two local targets. Each keeps its own power state.".into();
    }
    fn trigger(&mut self, index: usize) {
        if (index == 0 && self.porch.is_none()) || (index == 1 && self.street.is_none()) {
            self.last = "Place both copies first.".into();
            return;
        }
        self.power[index] = !self.power[index];
        self.count = self.count.saturating_add(1);
        self.last = format!(
            "Square {} → {}   ·   event {}",
            index + 1,
            ["porch", "streetlight"][index],
            self.count
        );
    }
    fn materialize(&self, u: &mut Screen<Self>) {
        let Some(template) = self.saved.clone() else {
            return;
        };
        let (item, note) = (u.item, u.note);
        look::button(u.w, u.row, "Place on canvas", move |w| {
            let mut copy = Self {
                bound: true,
                title: template.name.clone(),
                saved: Some(template.clone()),
                teal: template.teal,
                ..Self::default()
            };
            copy.pair();
            let mut child = store::native_item(&Entry {
                name: "Lamp controls",
                ..ENTRY
            });
            child.settings = vec![
                ("practice.lesson".into(), Value::Text(Self::NAME.into())),
                (
                    "practice.inputs".into(),
                    Value::Text(serde_json::to_string(&copy).unwrap().into()),
                ),
            ];
            let message = if store::add_beside(w, child, item) {
                "Placed Lamp controls with new local targets."
            } else {
                "Placement failed."
            };
            w.set(note, message.into());
        });
    }
    fn render(&self, a: &mut Art) {
        for (i, name) in ["Porch", "Streetlight"].iter().enumerate() {
            let y = 21. + 147. * i as f64;
            let revision = if i == 0 { &self.porch } else { &self.street };
            let tint = if revision.as_ref().map_or(self.teal, |r| r.teal) {
                MINT
            } else {
                SKY
            };
            let is_on = self.power[i];
            let c = if is_on { GOLD } else { DIM };
            a.rect(14., y, 620., 128., PANEL);
            a.rect(
                32.,
                y + 19.,
                if self.narrow { 100. } else { 185. },
                89.,
                if revision.is_some() || self.bound && i == 0 {
                    tint
                } else {
                    BG
                },
            );
            let label = revision.as_ref().map_or(&self.title, |r| &r.name);
            a.text(
                46.,
                y + 54.,
                &label
                    .chars()
                    .take(if self.narrow { 9 } else { 18 })
                    .collect::<String>(),
                if self.bound { BG } else { WHITE },
                16,
            );
            if let Some(r) = revision {
                a.text(46., y + 87., &format!("REV {}", r.id), BG, 12);
                a.line(
                    if self.narrow { 132. } else { 217. },
                    y + 63.,
                    545.,
                    y + 63.,
                    tint,
                    3.,
                );
                for x in [260., 478.] {
                    a.circle(x, y + 63., 6., WHITE);
                }
            }
            a.label(289., y + 40., name);
            if is_on {
                a.circle(558., y + 63., 49., "#926531");
                a.circle(558., y + 63., 39., "#d8913a");
            }
            a.circle(558., y + 63., 29., c);
            a.text(546., y + 68., if is_on { "ON" } else { "OFF" }, BG, 15);
        }
    }
    fn controls(&self, u: &mut Screen<Self>) {
        u.group("Blank Square");
        u.button("Bind lamp", |s| {
            s.bound = true;
            s.last = "Draft bound to porch.".into();
            if s.title.is_empty() {
                s.title = "Light".into()
            }
        });
        u.button("Change theme", |s| s.teal = !s.teal);
        u.input("Square label", &self.title, "Apply label", |s, t| {
            s.title = t.chars().take(24).collect()
        });
        u.button("Save Castle", Self::save);
        u.button("Place two copies", Self::pair);
        u.group("Test local connections");
        u.button("Toggle porch", |s| s.trigger(0));
        u.button("Toggle street", |s| s.trigger(1));
        u.button("Change width", |s| s.narrow = !s.narrow);
        u.button("Share revision", |s| {
            if let Some(r) = s.saved.clone()
                && s.street.is_some()
            {
                s.street = Some(r);
                s.last = "Updated copy 2. Local target and power preserved.".into();
            }
        });
        self.materialize(u);
        u.hint("Save a new revision after editing. Share it with copy 2 or place another independent pair on the canvas.");
        u.tool("Custom Castles");
        u.tool("Extension Editor");
        let mut a = Art::new();
        self.render(&mut a);
        u.chart("Two targets    /    Live preview",a,"Connections",format!("Porch {}   ·   Street {}   ·   Revision {}\n{}",power(self.power[0]),power(self.power[1]),self.saved.as_ref().map_or(0,|s|s.id),self.last),"A saved definition carries its label and color. Its target and output state belong to each placement.");
    }
    fn review(&self, u: &mut Screen<Self>) {
        u.group("Recorded Fiote thread");
        u.button("Load request", |s| {
            s.thread = true;
            s.report = "Second button toggles porch. Test the two targets.".into()
        });
        u.button(
            if self.allowed {
                "Revoke folder"
            } else {
                "Grant sample folder"
            },
            |s| s.allowed = !s.allowed,
        );
        u.button("Accept edit", |s| {
            if s.thread && s.allowed {
                s.patch = true;
                s.report = "Accepted one binding edit.".into();
            } else {
                s.report =
                    "No writable review. Load the request and grant the sample folder.".into()
            }
        });
        u.button("Test bindings", |s| {
            if !s.allowed || !s.thread {
                s.report = "Access denied · no sample folder.".into();
                return;
            }
            let mut local = Builder {
                bound: true,
                ..Builder::default()
            };
            local.save();
            local.pair();
            local.trigger(if s.patch { 1 } else { 0 });
            s.report = if local.power == [false, true] {
                "Passed · one event, one changed target."
            } else {
                "Failed · second control writes to porch."
            }
            .into();
        });
        u.group("Open separate tools");
        for n in [
            "Fiote Castle",
            "IDE Castle",
            "Terminal",
            "File Explorer Castle",
            "Laboratory",
        ] {
            u.tool(n);
        }
        let mut a = Art::new();
        a.text(20., 34., "SWITCH    /    Prepared thread", MINT, 17);
        a.line(28., 67., 28., 269., DIM, 1.);
        for (i, t) in [
            "Request   ·   keep the streetlight independent",
            "Before    ·   onPress(2) → toggle(porch)",
            "After       ·   onPress(2) → toggle(street)",
            "Test        ·   porch off, streetlight on",
        ]
        .iter()
        .enumerate()
        {
            let y = 77. + i as f64 * 59.;
            let ok = self.thread && (i < 2 || self.patch);
            a.circle(28., y, 7., if ok { MINT } else { DIM });
            a.text(51., y + 6., t, if ok { WHITE } else { DIM }, 16);
        }
        u.chart("Review an edit    /    Offline fixture",a,"Review",format!("{}   ·   {}\n{}",if self.allowed{"Sample access on"}else{"Folder closed"},if self.patch{"street target"}else{"porch target"},self.report),"The example runs a private two-output test. It has no provider or file access. The native tools above have their own permissions.");
    }
    fn surfaces(&self, u: &mut Screen<Self>) {
        u.group("Layout revision");
        u.button("Competing edits", |s| s.conflict = true);
        u.button("Keep Lingua layout", |s| {
            s.conflict = false;
            s.lingua = true;
            s.narrow = true
        });
        u.button("Tile window", |s| {
            s.room = false;
            s.table = false
        });
        u.button("Mount on wall", |s| {
            s.room = true;
            s.table = false
        });
        u.button("Projected table", |s| {
            s.table = true;
            s.room = false
        });
        u.group("Recorded hand");
        u.button("Calibrate", |s| {
            s.calibrated = true;
            s.covered = false;
        });
        u.button("Start drag", |s| {
            if s.calibrated && !s.covered {
                s.drag = true;
                s.pos = 44
            }
        });
        u.button("Move hand", |s| {
            if s.drag {
                s.pos = 74
            }
        });
        u.button("Cover camera", |s| {
            s.covered = true;
            s.drag = false
        });
        u.button("Return flat", |s| {
            s.room = false;
            s.table = false;
            s.drag = false;
        });
        u.tool("Pick model control points");
        let mut a = Art::new();
        let place = if self.table {
            "Table"
        } else if self.room {
            "Wall"
        } else {
            "Canvas"
        };
        if self.room {
            super::village::cabin(&mut a, 188., 280., true, 0, self.power[0]);
        }
        let x = if self.room { 355. } else { 50. };
        let w = if self.room { 238. } else { 540. };
        a.rect(x, 57., w, 215., PANEL);
        for (dx, dy) in [(9., 9.), (9., 206.), (w - 9., 9.), (w - 9., 206.)] {
            a.circle(
                x + dx,
                57. + dy,
                5.,
                if self.calibrated { MINT } else { DIM },
            );
        }
        let cx = x + 0.01 * self.pos.min(80) as f64 * w * 0.75 + 30.;
        a.rect(
            cx,
            123.,
            if self.narrow { 64. } else { 104. },
            72.,
            if self.conflict { RED } else { MINT },
        );
        if !self.covered {
            a.circle(cx + 22., 141., 9., if self.drag { GOLD } else { WHITE });
        }
        a.label(x, 37., place);
        u.chart("Surface rehearsal",a,"Surface",format!("{place}   ·   Selected square 1   ·   {}   ·   x {}%\n{}",if self.drag{"captured"}else{"released"},self.pos,if self.conflict{"Layout conflict"}else if self.lingua{"Lingua width accepted"}else{"Local layout"}),"Calibration and hand input are replayed locally. A covered camera must release the captured drag before moving the hand again.");
    }
}
pub(super) fn power(value: bool) -> &'static str {
    if value { "on" } else { "off" }
}
impl Lesson for Builder {
    const NAME: &'static str = "Studio";
    const TABS: &'static [&'static str] = &["Control", "Fiote", "Surfaces"];
    fn show(&self, u: &mut Screen<Self>) {
        match u.page {
            0 => self.controls(u),
            1 => self.review(u),
            _ => self.surfaces(u),
        }
    }
}
#[test]
fn target_state_is_local() {
    let mut b = Builder::default();
    b.save();
    assert!(b.saved.is_none());
    b.bound = true;
    b.save();
    b.pair();
    b.trigger(1);
    assert_eq!(b.power, [false, true]);
    let saved = serde_json::to_string(&b).unwrap();
    let mut other: Builder = serde_json::from_str(&saved).unwrap();
    other.trigger(0);
    assert_eq!(b.power, [false, true]);
    assert_eq!(other.power, [true, true]);
}

pub(super) fn paired() -> bool {
    let mut studio = Builder {
        bound: true,
        title: "Porch".into(),
        ..Default::default()
    };
    studio.save();
    studio.pair();
    studio.trigger(0);
    if studio.power != [true, false] {
        return false;
    }
    studio.trigger(1);
    studio.power == [true, true]
}
