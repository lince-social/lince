use super::*;

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct House {
    inside: bool,
    wide: bool,
    offset: i8,
    x: i8,
    y: i8,
    clock: bool,
    blocked: bool,
    table: bool,
    bank: bool,
    refit: bool,
    moved: bool,
    registered: bool,
    gap: bool,
    rescan: bool,
    chair: bool,
    ridge: bool,
    cut: bool,
    late: bool,
    removed: bool,
    afternoon: bool,
    tick: u8,
}
pub(super) fn fits(wide: bool, offset: i8, x: i8) -> bool {
    let half = if wide { 55 } else { 30 };
    (offset as i16 - x as i16).abs() * 10 + 38 <= half
}
pub(super) fn cabin(a: &mut Art, x: f64, y: f64, wide: bool, offset: i8, on: bool) {
    let dx = x + offset as f64 * 4.;
    let half = if wide { 22. } else { 12. };
    a.rect(x - 115., y - 125., 230., 125., "#d9ab78");
    a.path(
        &format!("M{} {} l48 -34 v125 l-48 34Z", x + 115., y - 125.),
        "#956d57",
        BG,
        1.,
    );
    a.path(
        &format!("M{} {} l115 -76 115 76Z", x - 115., y - 125.),
        "#f1cea2",
        BG,
        1.,
    );
    a.path(
        &format!("M{} {} l49 -32 132 83 -52 35Z", x, y - 201.),
        "#a35548",
        BG,
        1.,
    );
    a.path(
        &format!("M{} {} l130 -86 130 86", x - 130., y - 117.),
        "none",
        "#e57751",
        9.,
    );
    for i in 0..8 {
        let dy = y - 112. + 14. * i as f64;
        a.line(x - 114., dy, x + 114., dy, "#c29167", 1.2);
    }
    a.rect(dx - half, y - 85., 2. * half, 85., BG);
    a.line(dx - half, y - 85., dx + half, y - 85., MINT, 4.);
    for d in [-82., 79.] {
        a.rect(
            x + d - 20.,
            y - 94.,
            40.,
            45.,
            if on { GOLD } else { PANEL },
        );
        a.line(x + d, y - 94., x + d, y - 49., "#bb825d", 3.);
        a.line(x + d - 20., y - 72., x + d + 20., y - 72., "#bb825d", 3.);
    }
    if on {
        a.raw(&format!(
            r#"<circle cx="{dx}" cy="{}" r="32" fill="{GOLD}" opacity=".28"/>"#,
            y - 101.
        ));
    }
    a.circle(dx, y - 101., 7., if on { GOLD } else { BG });
}
impl House {
    fn advance(&mut self, dx: i8, dy: i8) {
        let x = self.x.saturating_add(dx).clamp(-21, 21);
        let y = self.y.saturating_add(dy).clamp(0, 13);
        self.blocked = (5..=7).contains(&y) && !fits(self.wide, self.offset, x);
        if !self.blocked {
            self.x = x;
            self.y = y;
            if y >= 8 {
                self.clock = true
            }
        }
    }
    fn walk(&mut self) {
        self.y = 0;
        for _ in 0..10 {
            self.advance(0, 1);
            if self.blocked {
                break;
            }
        }
    }
    fn shift(&mut self) {
        self.offset = if self.offset == 0 { 6 } else { 0 };
        self.y = 0;
        self.clock = false;
        self.blocked = false;
    }
    fn plan(&self, u: &mut Screen<Self>) {
        let dx = self.offset as f64 * 3.65;
        let half = if self.wide { 20. } else { 11. };
        let verdict = if self.blocked {
            "Blocked at the jamb"
        } else if self.y >= 8 {
            "Inside · clock running"
        } else if self.y >= 5 {
            "In the opening"
        } else {
            "At the porch"
        };
        u.group("South wall");
        u.button(
            if self.wide {
                "Narrow door"
            } else {
                "Widen door"
            },
            |s| {
                s.wide = !s.wide;
                s.y = 0;
                s.clock = false;
                s.blocked = false
            },
        );
        u.button("Move opening", House::shift);
        u.group("Walk the plan");
        u.button(
            if self.inside {
                "Elevation"
            } else {
                "Eye level"
            },
            |s| s.inside = !s.inside,
        );
        u.button("Walk through", House::walk);
        u.button("Line up", |s| {
            s.x = s.offset;
            s.blocked = false
        });
        for (n, x, y) in [
            ("Left", -1, 0),
            ("Right", 1, 0),
            ("Forward", 0, 1),
            ("Back", 0, -1),
        ] {
            u.button(n, move |s| s.advance(x, y));
        }
        u.button("Move table", |s| s.table = !s.table);
        u.hint("The visitor needs 760 mm including clearance. Widen the opening and walk again. Move the door without moving the visitor.");
        u.group("Open a separate study");
        u.tool("Structure");
        u.tool("Walk a composed place");
        u.tool("Lynx");
        let mut a = Art::new();
        a.rect(0., 226., 650., 94., "#1b463f");
        for (x, h) in [(22., 152.), (82., 130.), (331., 148.), (298., 96.)] {
            pine(&mut a, x, 238., h);
        }
        a.path(
            &format!(
                "M{} 235 l-46 85 h144 l-48 -85Z",
                145. + self.offset as f64 * 4.
            ),
            "#927d63",
            "none",
            0.,
        );
        cabin(&mut a, 170., 242., self.wide, self.offset, self.clock);
        a.label(17., 26., "SOUTH   /   porch");
        if self.inside {
            self.eye(&mut a);
        }
        a.rect(357., 19., 275., 280., PANEL);
        a.label(375., 45., "PLAN   /   6 m × 4 m");
        a.rect(385., 70., 219., 146., "#47505a");
        a.path("M385 216V70H604V216", "none", WHITE, 6.);
        a.line(385., 216., 494. + dx - half, 216., MINT, 6.);
        a.line(494. + dx + half, 216., 604., 216., MINT, 6.);
        a.rect(
            if self.table { 545. } else { 410. },
            111.,
            41.,
            48.,
            "#b68057",
        );
        a.rect(462., 78., 70., 9., GOLD);
        let px = 494. + self.x as f64 * 3.65;
        let py = 270. - self.y as f64 * 9.;
        a.line(px, 270., px, py, SKY, 2.);
        a.circle(px, py, 14., if self.blocked { RED } else { SKY });
        a.circle(px, py - 5., 4., BG);
        let angle = if self.clock {
            (self.tick as f64 * 0.24).sin() * 0.42
        } else {
            0.
        };
        a.circle(552., 157., 13., GOLD);
        a.line(
            552.,
            167.,
            552. + angle.sin() * 34.,
            167. + angle.cos() * 34.,
            WHITE,
            2.,
        );
        a.circle(552. + angle.sin() * 34., 167. + angle.cos() * 34., 5., GOLD);
        let width = if self.wide { 1100 } else { 600 };
        u.chart("Mill house    /    Entrance",a,"Passage",format!("{verdict}   ·   Door {width} mm   ·   Margin {:+} mm\nVisitor x {:+.1} m   ·   Opening {:+.1} m   ·   Clock {}",width-760,self.x as f64/10.,self.offset as f64/10.,if self.clock{"started"}else{"still"}),"The blue footprint is the visitor. Mint marks the same wall in elevation and plan. Press Play to watch the pendulum after entry.");
    }
    fn survey(&self, u: &mut Screen<Self>) {
        u.group("Survey    /    Two captures");
        u.button("Register baseline", |s| s.registered = true);
        u.button("Fill floor gap", |s| s.gap = s.registered);
        u.button("Compare depth", |s| s.rescan = s.registered);
        u.button("Accept chair", |s| s.chair = s.rescan);
        u.button("Move table", |s| s.table = !s.table);
        u.hint("A–B spans 300 px in the scan and 6 m on site. Check C at 201 px against the separate 4 m measurement. Only the chair belongs to the second capture.");
        u.tool("Reconstruct supplied photographs");
        u.tool("Measured registration");
        u.tool("Reconstruct changing geometry");
        let mut a = Art::new();
        let scale = if self.registered { 0.02 } else { 0.018 };
        for i in 0..2 {
            let x = 24. + i as f64 * 320.;
            a.rect(x, 48., 278., 197., PANEL);
            a.text(
                x,
                30.,
                if i == 0 {
                    "A   /   measured plan"
                } else {
                    "B   /   observed layer"
                },
                MINT,
                16,
            );
            let width = if i == 0 {
                248.
            } else {
                scale * 300. * 248. / 6.
            };
            a.rect(x + 15., 66., width, 162., "#375363");
            if i == 1 && !self.gap {
                a.rect(x + 127., 167., 58., 44., BG);
            }
            for j in 0..3 {
                let bx = if j == 1 { x + 15. + width } else { x + 15. };
                let by = if j == 2 { 228. } else { 66. };
                a.circle(bx, by, 6., GOLD);
                a.label(bx + 4., by - 7., ["A", "B", "C"][j]);
            }
            a.rect(x + 70., 86., 108., 11., "#cd9261");
            a.rect(x + 90., 84., 45., 7., MINT);
            a.rect(
                x + if self.table { 159. } else { 72. },
                120.,
                49.,
                40.,
                GOLD,
            );
            a.rect(x + if self.chair { 111. } else { 53. }, 185., 23., 21., SKY);
            if self.rescan && !self.chair && i == 1 {
                a.rect(x + 111., 185., 23., 21., RED);
            }
        }
        a.label(23.,282.,"Blue   chair      Red   proposed position      Gold   table      Mint   panel on shelf");
        u.chart("Register, compare and merge",a,"Survey check",format!("Scale {:.3} m/px   ·   Independent residual {:+.0} mm\nFloor {}   ·   Chair {}   ·   Hand-built shelf and panel kept",scale,(201.*scale-4.)*1000.,if self.gap{"filled"}else{"gap"},if self.chair{"updated"}else{"original"}),"Synthetic surveyed points. Try a hand edit before merging the second observation. Open the reconstruction tools for the full image workflow.");
    }
    fn valley(&self, u: &mut Screen<Self>) {
        u.group("Watermill");
        u.button("Move house", |s| s.moved = !s.moved);
        u.button("Move riverbank", |s| s.bank = !s.bank);
        u.button("Apply Fiote refit", |s| s.refit = s.bank);
        u.hint("Recorded local suggestion: translate the wheel and mill by the measured bank shift. Keep the hand-placed house, table and chair.");
        u.group("Road and crossing");
        u.button(
            if self.ridge {
                "Valley road"
            } else {
                "Ridge road"
            },
            |s| s.ridge = !s.ridge,
        );
        u.button("Carve passage", |s| s.cut = !s.cut);
        u.button("Delay truck", |s| s.late = !s.late);
        u.button(
            if self.removed {
                "Discard trial"
            } else {
                "Remove support"
            },
            |s| {
                s.removed = !s.removed;
                s.tick = 0
            },
        );
        u.button("Change sun", |s| s.afternoon = !s.afternoon);
        u.tool("Surveyed corridor");
        let mut a = Art::new();
        a.rect(0., 0., 650., 320., "#224c43");
        let river = if self.bank { 372. } else { 310. };
        let wheel = if self.refit { 372. } else { 310. };
        a.path(
            &format!("M{river} -20 q-43 97 4 182t0 183"),
            "none",
            "#3888ac",
            66.,
        );
        for j in 0..18 {
            let x = 24. + ((j * 139) % 615) as f64;
            if (x - river).abs() > 105. {
                pine(&mut a, x, 60. + ((j * 65) % 218) as f64, 38.);
            }
        }
        let x = if self.moved { 528. } else { 480. };
        a.rect(
            x - 50.,
            41.,
            106.,
            70.,
            if self.late { PANEL } else { "#de9864" },
        );
        a.line(x - 46., 75., x + 52., 75., WHITE, 3.);
        a.rect(wheel - 129., 61., 93., 76., "#9f6342");
        a.circle(wheel - 34., 101., 29., GOLD);
        a.circle(wheel - 34., 101., 24., BG);
        for j in 0..6 {
            let ang = (self.tick as f64 * 0.1) + (j as f64 * std::f64::consts::PI / 3.);
            a.line(
                wheel - 34.,
                101.,
                wheel - 34. + ang.sin() * 26.,
                101. + ang.cos() * 26.,
                GOLD,
                3.,
            );
        }
        let y = if self.ridge { 163. } else { 230. };
        let bend = if self.removed {
            (4.905 * (self.tick as f64 / 30.).powi(2) * 24.).min(65.)
        } else {
            0.
        };
        a.path(
            &format!("M0 280L{} {y} M{} {y} L650 260", river - 44., river + 77.),
            "none",
            "#bfa986",
            17.,
        );
        a.path(
            &format!(
                "M{} {y} L{} {} L{} {y}",
                river - 44.,
                river + 17.,
                y + bend,
                river + 77.
            ),
            "none",
            if self.removed { RED } else { WHITE },
            10.,
        );
        if !self.removed {
            a.circle(river + 17., y, 9., GOLD);
        }
        a.text(
            18.,
            25.,
            if self.refit == self.bank {
                "Wheel aligned"
            } else {
                "Water misses the wheel"
            },
            WHITE,
            17,
        );
        let len = if self.ridge { 480 } else { 360 };
        let cut = if self.cut { 78 } else { 0 };
        a.label(
            18.,
            302.,
            if self.afternoon {
                "16:00    /    west slope sun"
            } else {
                "09:00    /    east slope sun"
            },
        );
        u.chart("Valley    /    Crossing trial",a,"Construction",format!("Road {len} m   ·   Cut {} m³   ·   Trees {}   ·   Runoff {:.1} m³\n{}   ·   {}   ·   {}",len/3+cut,if self.ridge{12}else{8},len as f64*4.*0.02*0.7,if self.late{"Kitchen and hall waiting"}else{"All rooms supplied"},if self.cut{"Clear 3.2 m"}else{"Overhang 2.6 m"},if self.removed{"Support missing"}else{"Support in place"}),"Quantities assume a four-metre road and 20 mm of rain. Play the unsupported span trial, then discard it to restore the bridge. The work quantities stay intact.");
    }
}
fn pine(a: &mut Art, x: f64, y: f64, h: f64) {
    a.line(x, y, x, y - h * 0.56, "#ac7950", 5.);
    a.path(
        &format!("M{x} {} l{} {} h{} Z", y - h, -h * 0.26, h * 0.88, h * 0.52),
        "#3d8970",
        "#225b4d",
        1.,
    );
}
impl Lesson for House {
    const NAME: &'static str = "Village";
    const TABS: &'static [&'static str] = &["House", "Survey", "Valley"];
    fn clock(&self, page: usize) -> Option<Clock> {
        (page != 1).then_some(Clock {
            label: "Frame",
            first: 0,
            last: 60,
            tick: self.tick.min(60) as u16,
            ms: 75,
        })
    }
    fn seek(&mut self, _: usize, tick: u16) {
        self.tick = tick.min(60) as u8;
    }
    fn show(&self, u: &mut Screen<Self>) {
        match u.page {
            0 => self.plan(u),
            1 => self.survey(u),
            _ => self.valley(u),
        }
    }
}
#[test]
fn entrance_and_shift() {
    let mut s = House::default();
    s.walk();
    assert!(s.blocked && !s.clock);
    s.wide = true;
    s.walk();
    assert!(s.clock);
    s.shift();
    s.walk();
    assert!(s.blocked);
    s.x = s.offset;
    s.walk();
    assert!(s.clock);
}
impl House {
    fn eye(&self, a: &mut Art) {
        let map = |x: f64, z: f64, d: f64| {
            (
                171. + 160. * (x - self.x as f64 * 0.1) / d,
                132. + 160. * (1.55 - z) / d,
            )
        };
        let d = 1.5 - self.y as f64 * 0.25;
        a.raw(r#"<svg x="0" y="0" width="346" height="320" overflow="hidden">"#);
        a.rect(0., 0., 346., 320., PANEL);
        a.rect(0., 132., 346., 188., "#654c43");
        for j in -7..=7 {
            let (x, y) = map(j as f64 * 0.5, 0., d + 4.);
            let (u, v) = map(j as f64 * 0.5, 0., 0.2);
            a.line(x, y, u, v, "#926f5e", 1.5);
        }
        let mut panel = |x: f64, z: f64, w: f64, h: f64, depth: f64, c: &str| {
            let (sx, sy) = map(x, z + h, depth);
            a.rect(sx, sy, 160. * w / depth, 160. * h / depth, c);
        };
        panel(-3., 0., 6., 3., 4. + d, "#9a6e4d");
        panel(-1.9, 1.1, 1.5, 1.2, 3.95 + d, SKY);
        panel(0.6, 1.35, 1.8, 0.18, 3.93 + d, GOLD);
        panel(
            if self.table { 0.9 } else { -1.8 },
            0.75,
            1.0,
            0.11,
            2.3 + d,
            GOLD,
        );
        if d > 0. {
            let x = self.offset as f64 / 10.;
            let half = if self.wide { 0.55 } else { 0.30 };
            panel(-4., 0., 4. + x - half, 3., d, "#cd9d73");
            panel(x + half, 0., 4. - x - half, 3., d, "#ca976b");
            panel(x - half, 2.1, half * 2., 0.9, d, "#bf8d68");
            panel(x - half, 2.1, half * 2., 0.04, d, MINT);
        }
        a.rect(10., 8., 236., 29., BG);
        a.label(19., 28., &format!("Eye 1.55 m    /    Door {d:+.2} m"));
        a.raw("</svg>");
    }
}
