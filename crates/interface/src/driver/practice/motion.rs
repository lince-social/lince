use super::*;
use lince_components::lynx::Frame;
use std::sync::OnceLock;

#[derive(Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub(super) struct Clip {
    frame: u8,
    mark: u8,
    side: bool,
    slow: bool,
    ghost: bool,
    log: bool,
    muted: bool,
    high: bool,
    fixed: bool,
    strands: bool,
    blend: bool,
    broken: bool,
    color: String,
    second: bool,
    reverse: bool,
    focus: bool,
    score: u8,
    throws: u8,
    miss: bool,
}
pub(super) fn enters(before: u16, after: u16, away: bool) -> bool {
    !away && before < 31 && after >= 31
}
fn track() -> &'static [[f32; 4]; 61] {
    static TRACK: OnceLock<[[f32; 4]; 61]> = OnceLock::new();
    TRACK.get_or_init(|| {
        std::array::from_fn(|i| {
            Frame::jump_phase(i as f32 / 60., false, false)
                .paw_centres()
                .map(|p| (p[2] - 0.045).max(0.))
        })
    })
}
fn landing() -> usize {
    (31..=60)
        .find(|&i| track()[i].iter().any(|z| *z < 0.006))
        .unwrap_or(60)
}
fn garden(rounds: u8, alternate: bool) -> [[bool; 24]; 16] {
    let mut cells =
        std::array::from_fn(|j| std::array::from_fn(|i| (i * i + 3 * j + i * j + 7) % 11 < 3));
    for _ in 0..rounds.min(60) {
        cells = std::array::from_fn(|j| {
            std::array::from_fn(|i| {
                let mut n = 0;
                for dj in [15, 0, 1] {
                    for di in [23, 0, 1] {
                        if (di != 0 || dj != 0) && cells[(j + dj) % 16][(i + di) % 24] {
                            n += 1
                        }
                    }
                }
                n == 3 || cells[j][i] && n == 2 || alternate && n == 6
            })
        });
    }
    cells
}
fn flight(t: f64, reverse: bool) -> (f64, f64) {
    let t1 = t.min(1.);
    let t2 = (t - 1.).max(0.) * 0.5;
    let y = 0.3 + 5.4 * t1 - 4.905 * t1 * t1
        + (5.4 - 9.81 * t1) * t2
        + if reverse {
            5. * t2 * t2
        } else {
            -0.8 * t2 * t2
        };
    (40. + 280. * (t1 + t2), y.max(0.))
}
impl Clip {
    fn jump(&self, u: &mut Screen<Self>) {
        let tick = self.frame.min(60) as usize;
        let contact = landing();
        let obstacle = if self.log { 41 } else { 30 };
        let gap = track()[obstacle]
            .iter()
            .copied()
            .fold(f32::INFINITY, f32::min)
            - 0.18;
        u.group("Winter coat    /    Jump");
        u.button("Takeoff", |s| s.frame = 14);
        u.button("Apex", |s| s.frame = 30);
        u.button("Landing", move |s| s.frame = contact as u8);
        u.button(
            if self.slow {
                "Normal speed"
            } else {
                "Slow motion"
            },
            |s| s.slow = !s.slow,
        );
        u.button("Move log", |s| s.log = !s.log);
        u.button("Side camera", |s| s.side = !s.side);
        u.button("Ghost light", |s| s.ghost = !s.ghost);
        u.button(if self.muted { "Enable cue" } else { "Mute cue" }, |s| {
            s.muted = !s.muted
        });
        u.group("Clip marker");
        u.button("Mark frame", |s| s.mark = s.frame);
        u.button("Go to mark", |s| s.frame = s.mark.min(60));
        u.hint(&format!("Mark {} / 60. Choose Landing for the first pad within 6 mm of the floor after the apex. Playback sounds the contact. Seeking stays quiet.",self.mark));
        u.tool("Lynx");
        u.tool("Character detail");
        let mut a = Art::new();
        a.rect(
            10.,
            10.,
            300.,
            299.,
            if self.ghost { "#19182c" } else { "#37434c" },
        );
        a.lynx(
            Frame::jump_phase(tick as f32 / 60., self.side, self.ghost),
            10,
            10,
            298,
        );
        a.text(327., 33., "PAW HEIGHT   /   four pads", WHITE, 15);
        for j in 0..4 {
            let mut d = String::new();
            for (i, h) in track().iter().enumerate() {
                d.push_str(&format!(
                    "{}{} {} ",
                    if i == 0 { "M" } else { "L" },
                    332 + i * 5,
                    213. - h[j] * 240.
                ));
            }
            a.path(&d, "none", [MINT, SKY, GOLD, "#e4a2ff"][j], 2.);
        }
        let c = if gap < 0. { RED } else { GOLD };
        a.rect(328. + obstacle as f64 * 5., 169.8, 8., 43.2, c);
        let x = 332. + tick as f64 * 5.;
        a.line(x, 48., x, 226., WHITE, 1.3);
        a.label(330., 247., "0");
        a.label(462., 247., "apex");
        a.label(616., 247., "60");
        for (i, z) in track()[tick].iter().enumerate() {
            a.circle(
                345. + i as f64 * 74.,
                279.,
                6.,
                if *z < 0.006 { MINT } else { DIM },
            );
            a.text(
                355. + i as f64 * 74.,
                284.,
                ["FL", "FR", "HL", "HR"][i],
                WHITE,
                13,
            );
        }
        u.chart("Contact sheet    /    Winter lynx",a,"Jump",format!("Frame {tick}   ·   Landing {contact}   ·   Log {}   ·   Gap {:+.0} mm\nFront left {:.0} mm   ·   Front right {:.0} mm   ·   {}",if gap>=0.{"clear"}else{"hit"},gap*1000.,track()[tick][0]*1000.,track()[tick][1]*1000.,if self.muted{"muted"}else{"cue enabled"}),"Model-space heights from the four skinned paw joints. The amber bar tests a 180 mm obstacle at the selected point in the jump. The test marks collisions without changing the clip.");
    }
    fn rig(&self, u: &mut Screen<Self>) {
        u.group("Rig and target");
        u.button("Raise target", |s| s.high = !s.high);
        u.button("Repair elbow weight", |s| s.fixed = true);
        u.button("Blend walk", |s| s.blend = !s.blend);
        u.button("Add strands", |s| s.strands = !s.strands);
        u.group("Coat tint");
        u.input(
            "Tint hex",
            if self.color.is_empty() {
                "#50e6c5"
            } else {
                &self.color
            },
            "Apply tint",
            |s, t| {
                s.broken = !valid(&t);
                if !s.broken {
                    s.color = t
                }
            },
        );
        u.button("Break tint", |s| s.broken = true);
        u.button("Restore tint", |s| {
            s.broken = false;
            s.color.clear()
        });
        u.tool("Rigged arm");
        u.tool("Articulated pose");
        u.tool("Mechanism editor");
        let mut a = Art::new();
        let t = self.frame as f64 * 0.18;
        let dy = if self.blend { 10. * t.sin() } else { 0. };
        let y = if self.high { 65. } else { 144. };
        let dx: f64 = 141.;
        let dist = dx.hypot(y - 203. - dy);
        let ang = (y - 203. - dy).atan2(dx) - (dist / 210.).clamp(-1., 1.).acos();
        let ex = 115. + 105. * ang.cos();
        let ey = 203. + dy + 105. * ang.sin();
        let color = if valid(&self.color) {
            &self.color
        } else {
            MINT
        };
        a.line(26., 270., 623., 270., DIM, 2.);
        a.circle(113., 156. + dy, 28., WHITE);
        a.line(115., 203. + dy, 115., 267., SKY, 24.);
        a.line(115., 203. + dy, ex, ey, color, 16.);
        a.line(
            ex,
            if self.fixed { ey } else { ey + 23. },
            256.,
            y,
            color,
            14.,
        );
        a.circle(ex, ey, 7., if self.fixed { WHITE } else { RED });
        a.rect(521., 55., 17., 208., GOLD);
        a.line(255., 54., 603., 54., GOLD, 9.);
        a.line(256., 54., 256., y, WHITE, 3.);
        a.circle(256., y, 9., RED);
        if self.strands {
            for i in 0..10 {
                a.path(
                    &format!(
                        "M{} {} q-16 28 {} 45",
                        ex + i as f64 * 1.4,
                        ey,
                        (t + i as f64 * 0.06).sin() * 12.
                    ),
                    "none",
                    GOLD,
                    1.,
                );
            }
        }
        a.label(26., 32., "2 × 105    /    arm");
        a.label(427., 32., "Hoist");
        u.chart("Pose    /    Joint and crane",a,"Rig check",format!("Reach {dist:.1} / 210   ·   Elbow error {}   ·   {}",if self.fixed{0}else{23},if self.broken{"Invalid tint · previous color kept"}else{"Tint accepted"}),"The arm uses two-link inverse kinematics. The crane follows the same target. Blend changes shoulder height and the strands follow the joint.");
    }
    fn cells(&self, u: &mut Screen<Self>) {
        u.group("One seed, two gardens");
        u.button("Change rule B", |s| s.second = !s.second);
        u.hint("A cell survives with two or three neighbours. Birth needs three. Add births with six neighbours to B, then rewind to check the seed.");
        u.tool("Cell garden");
        let mut a = Art::new();
        let mut count = [0; 2];
        for (i, n) in count.iter_mut().enumerate() {
            let x = 14. + i as f64 * 325.;
            a.label(
                x,
                34.,
                if i == 1 && self.second {
                    "B   /   B36 · S23"
                } else if i == 1 {
                    "B   /   B3 · S23"
                } else {
                    "A   /   B3 · S23"
                },
            );
            for (j, row) in garden(self.frame, i == 1 && self.second).iter().enumerate() {
                for (k, alive) in row.iter().enumerate() {
                    *n += *alive as usize;
                    a.rect(
                        x + k as f64 * 12.5,
                        58. + j as f64 * 12.5,
                        11.,
                        11.,
                        if !alive {
                            PANEL
                        } else if i == 1 {
                            GOLD
                        } else {
                            MINT
                        },
                    );
                }
            }
            a.label(x, 291., &format!("{n} alive"));
        }
        u.chart("Cellular automata    /    Looping edges",a,"Garden census",format!("Generation {}   ·   A {}   ·   B {}",self.frame,count[0],count[1]),"Both grids start from one deterministic 24 × 16 pattern. A seek reconstructs every generation.");
    }
    fn arcade(&self, u: &mut Screen<Self>) {
        u.group("Two Areas");
        u.button("Reverse gravity", |s| s.reverse = !s.reverse);
        u.button("Move path", |s| s.miss = !s.miss);
        u.button("Rewind", |s| s.frame = 0);
        u.button(
            if self.focus {
                "Leave cabinet"
            } else {
                "Enter cabinet"
            },
            |s| s.focus = !s.focus,
        );
        u.button("Action", |s| {
            if s.focus {
                s.score = s.score.saturating_add(1)
            } else {
                s.throws = s.throws.saturating_add(1);
                s.frame = 0
            }
        });
        u.hint("Action goes to one target at a time. Play a throw past the border and listen for a single cue. Pause and seek back across the line.");
        u.tool("Cell garden");
        let mut a = Art::new();
        a.rect(322., 15., 315., 277., PANEL);
        a.label(15., 39., "A    /    1× clock");
        a.label(340., 39., "B    /    ½ clock");
        a.line(
            320.,
            59.,
            320.,
            283.,
            if self.miss { DIM } else { GOLD },
            2.,
        );
        for i in 0..=60 {
            let (x, y) = flight(i as f64 / 30., self.reverse);
            let h = 260. - 70. * y - if self.miss { 110. } else { 0. };
            a.circle(
                x,
                h,
                if i == self.frame { 10. } else { 2. },
                if i == self.frame { GOLD } else { MINT },
            );
        }
        u.chart("Gravity arcade    /    Focus",a,"Arcade",format!("Focus {}   ·   Cabinet {}   ·   Throws {}   ·   {}",if self.focus{"cabinet"}else{"canvas"},self.score,self.throws,if !self.miss&&self.frame>30{"inside"}else{"outside"}),"Gravity changes at the boundary. The second clock runs at half speed. Moving the path bypasses the trigger.");
    }
}
fn valid(s: &str) -> bool {
    s.len() == 7 && s.starts_with('#') && s.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit)
}
impl Lesson for Clip {
    const NAME: &'static str = "Motion";
    const TABS: &'static [&'static str] = &["Jump", "Rig", "Gardens", "Arcade"];
    fn clock(&self, _: usize) -> Option<Clock> {
        Some(Clock {
            label: "Frame",
            first: 0,
            last: 60,
            tick: self.frame.min(60) as u16,
            ms: if self.slow { 176 } else { 68 },
        })
    }
    fn seek(&mut self, _: usize, t: u16) {
        self.frame = t.min(60) as u8
    }
    fn cue(&self, prev: &Self, page: usize) -> bool {
        !self.muted
            && self.frame == prev.frame.saturating_add(1)
            && ((page == 0 && self.frame as usize == landing())
                || (page == 3 && enters(prev.frame as u16, self.frame as u16, self.miss)))
    }
    fn show(&self, u: &mut Screen<Self>) {
        match u.page {
            0 => self.jump(u),
            1 => self.rig(u),
            2 => self.cells(u),
            _ => self.arcade(u),
        }
    }
}
#[test]
fn marked_contact_and_seed() {
    assert!((41..=49).contains(&landing()));
    assert!(track()[30].iter().all(|z| *z > 0.18));
    assert_eq!(garden(0, true), garden(0, false));
    assert_ne!(garden(12, true), garden(12, false));
    assert_eq!((1..=60).filter(|i| enters(i - 1, *i, false)).count(), 1);
}
