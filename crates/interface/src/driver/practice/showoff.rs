use super::*;
use crate::driver::ailuros_project::workshop::check_module;
use lince_components::lynx::Frame;

const STOPS: [(&str, &str, &str); 9] = [
    (
        "Scale",
        "Find front door",
        "Bookmark the entrance by Redenção in Porto Alegre. Use the map to return.",
    ),
    (
        "Village",
        "Open entrance",
        "Widen the doorway. Try a first visit before the repair.",
    ),
    (
        "Commons",
        "Confirm transfer",
        "Trace L057 to Curitiba. Receive an unused B43 from the later ocean lot.",
    ),
    (
        "Matter",
        "Test bracket",
        "Compare 0° and 45° under one 10 N load and keep the stiffer mounting.",
    ),
    (
        "Ailuros",
        "Move jumper",
        "Restore the ground return. Check current and voltage under load.",
    ),
    (
        "Geist",
        "Keep fresh rule",
        "Compare the same approach with and without a freshness check.",
    ),
    (
        "Studio",
        "Save switches",
        "Bind two copies. The porch and streetlight must switch independently.",
    ),
    (
        "Motion",
        "Replay visit",
        "Cross the trigger. Test the same jump with the path moved away.",
    ),
    (
        "Desk",
        "Close request",
        "Attach the receipt and the latest passing visit to the repair Record.",
    ),
];
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Tour {
    stop: u8,
    bookmark: bool,
    map: bool,
    wide: bool,
    x: i8,
    door: i8,
    received: bool,
    bracket: bool,
    jumper: bool,
    rule: bool,
    stale: bool,
    paired: bool,
    street: bool,
    manual: bool,
    miss: bool,
    lit: bool,
    passes: u16,
    request: desk::Task,
    prepared: bool,
    takeover: bool,
    quiet: bool,
    query: String,
    status: String,
    old_view: Option<u8>,
}
impl Default for Tour {
    fn default() -> Self {
        let mut request = desk::Task::default();
        request.repair = true;
        Self {
            stop: 0,
            bookmark: false,
            map: false,
            wide: false,
            x: 0,
            door: 0,
            received: false,
            bracket: false,
            jumper: false,
            rule: false,
            stale: false,
            paired: false,
            street: true,
            manual: false,
            miss: false,
            lit: false,
            passes: 0,
            request,
            prepared: false,
            takeover: false,
            quiet: false,
            query: String::new(),
            status: String::new(),
            old_view: None,
        }
    }
}
impl Tour {
    fn index(&self) -> usize {
        self.stop.min(8) as usize
    }
    fn walk(&self) -> bool {
        village::fits(self.wide, self.door, self.x)
    }
    fn change(&mut self) {
        self.lit = false;
        self.request.done = false;
        self.request.evidence = false;
        self.status = "Inputs changed. Repeat the visitor test.".into();
    }
    fn switch(&mut self) {
        self.manual = !self.manual;
        self.status = format!(
            "Porch switch {}. Streetlight unchanged.",
            studio::power(self.manual)
        );
    }
    fn trials(&mut self) {
        let power = self.received && self.jumper && self.bracket;
        let usable = self.rule && !self.stale && self.paired;
        let crossed = motion::enters(0, 60, self.miss);
        self.change();
        self.manual = false;
        self.lit = power && usable && crossed && self.walk() && self.bookmark;
        if self.lit {
            self.passes = self.passes.saturating_add(1);
        }
        self.status = if !self.walk() {
            "Blocked · line up with the entrance."
        } else if !crossed {
            "Miss · no entry, no cue."
        } else if !power {
            "Dark · check transfer, bracket and lamp return."
        } else if self.stale {
            "Ignored · stale reading."
        } else if !usable {
            "Dark · set the rule and bind both switches."
        } else if !self.bookmark {
            "Locate the entrance first."
        } else {
            "Passed · one entry, one light cue."
        }
        .into();
    }
    fn perform(&mut self) {
        match self.index() {
            0 => {
                self.bookmark = true;
                self.map = false;
                self.status = "Saved · Porto Alegre → Redenção → front door.".into()
            }
            1 => {
                self.wide = true;
                self.x = self.door;
                self.trials()
            }
            2 => {
                if let Some(info) = commons::spare() {
                    self.received = true;
                    self.status = format!("Receipt 1 · {info}");
                } else {
                    self.status = "No compatible spare available.".into()
                }
            }
            3 => {
                let a = matter::deflection(0, false, 10.);
                let b = matter::deflection(45, false, 10.);
                self.bracket = b < a;
                self.status = format!("10 N   ·   0° {a:.3} mm   ·   45° {b:.3} mm. Pinned 45°.");
            }
            4 => {
                self.change();
                self.jumper = !self.jumper;
                match check_module(false, self.jumper) {
                    Ok((rev, amps)) => {
                        self.status = format!(
                            "B43 revision {rev}   ·   {:.2} mA   ·   {:.2} V at 100 Ω",
                            amps * 1000.,
                            amps * 100.
                        )
                    }
                    Err(e) => {
                        self.jumper = false;
                        self.status = e
                    }
                }
            }
            5 => {
                self.rule = true;
                self.stale = false;
                self.status = "Fresh entry accepted. Stale entry rejected.".into()
            }
            6 => {
                self.paired = studio::paired();
                self.status = "Two targets · independent lamp states.".into()
            }
            7 => self.trials(),
            _ => {
                if self.received && self.lit && self.passes > 0 {
                    self.request.evidence = true;
                    self.request.complete();
                    self.status = "Done · R01 and visit attached. Work log 15 min.".into()
                } else {
                    self.status = "Still open · repeat the visitor test after repair.".into()
                }
            }
        }
    }
    fn choose(&mut self, n: usize) {
        self.stop = n.min(8) as u8;
        self.status.clear();
        self.map = false;
    }
    fn prepare(&mut self) {
        let stop = self.index();
        for i in 0..stop {
            self.choose(i);
            if i != 4 || !self.jumper {
                self.perform()
            }
        }
        self.choose(stop);
        self.prepared = true;
        self.status = "Sample steps applied to this tour only.".into();
    }
    fn scene(&self) -> Art {
        let mut a = Art::new();
        if self.map || !self.bookmark {
            a.circle(184., 156., 136., "#235e91");
            a.path(
                "M83 98 L147 77 204 95 268 129 242 164 220 171 201 206 152 270 141 187 104 143 Z",
                "#448e73",
                MINT,
                1.,
            );
            for i in 0..4 {
                let y = 85. + i as f64 * 46.;
                a.line(68., y, 298., y, "#70a1bd", 0.6);
            }
            a.circle(192., 202., 8., GOLD);
            a.path("M192 202L364 132H584", "none", GOLD, 2.);
            a.text(366., 117., "Porto Alegre", WHITE, 22);
            a.label(366., 160., "South America   /   Brazil");
            a.label(366., 186., "Rio Grande do Sul");
            a.label(366., 212., "Redenção   /   Porch 01");
        } else {
            a.circle(49., 52., 25., "#e7e7cb");
            a.rect(0., 241., 650., 79., "#21443e");
            a.rect(0., 275., 650., 39., "#54616a");
            for j in 0..7 {
                a.rect(16. + j as f64 * 97., 291., 57., 4., WHITE);
            }
            let lit = self.lit || self.manual && self.jumper && self.received;
            village::cabin(&mut a, 325., 246., self.wide, self.door, lit);
            a.line(571., 76., 571., 270., DIM, 7.);
            a.line(536., 76., 571., 76., DIM, 6.);
            if self.street {
                a.raw(r#"<path d="M535 88L488 270H605Z" fill="gold" opacity=".17"/>"#);
            }
            a.circle(536., 86., 11., if self.street { GOLD } else { PANEL });
            a.label(583., 156., "L057");
            let x = if self.miss {
                26
            } else if self.lit {
                215
            } else {
                92
            };
            a.lynx(
                Frame::jump_phase(if self.lit { 0.75 } else { 0. }, false, false),
                x,
                145,
                148,
            );
            if self.paired {
                a.rect(402., 178., 17., 26., if lit { GOLD } else { BG });
            }
            a.text(
                18.,
                116.,
                if lit { "PORCH ON" } else { "PORCH OFF" },
                if lit { GOLD } else { DIM },
                16,
            );
            a.text(
                18.,
                138.,
                if self.miss { "Path outside" } else { "Visitor" },
                WHITE,
                13,
            );
        }
        a
    }
    fn tour(&self, u: &mut Screen<Self>) {
        let i = self.index();
        let (name, action, next) = STOPS[i];
        u.group(&format!("0{}    /    {name}", i + 1));
        u.hint(next);
        u.button(action, Self::perform);
        match i {
            0 => u.button(
                if self.map {
                    "Return to door"
                } else {
                    "View map"
                },
                |s| s.map = !s.map,
            ),
            1 => {
                u.button("Shift door", |s| {
                    s.door = if s.door == 0 { 6 } else { 0 };
                    s.change()
                });
                u.button("Try entry", Self::trials);
            }
            2 => u.button("Replay receipt", Self::perform),
            3 => u.button("Remove bracket", |s| {
                s.bracket = false;
                s.change()
            }),
            4 => u.tool("Ailuros workbench"),
            5 => {
                u.button("Stale reading", |s| {
                    s.stale = true;
                    s.change();
                    s.status = if s.rule {
                        "Ignored · stale reading."
                    } else {
                        "Unfiltered · stale reading accepted."
                    }
                    .into()
                });
                u.button("Disable rule", |s| {
                    s.rule = false;
                    s.change()
                });
            }
            6 => {
                u.button("Porch switch", |s| {
                    if s.paired {
                        s.switch()
                    }
                });
                u.button("Street switch", |s| {
                    if s.paired {
                        s.street = !s.street
                    }
                });
            }
            7 => {
                u.button("Shift path", |s| {
                    s.miss = !s.miss;
                    s.change()
                });
                u.button("Shift opening", |s| {
                    s.door = if s.door == 0 { 6 } else { 0 };
                    s.change()
                });
                u.button("Line up", |s| {
                    s.x = s.door;
                    s.change()
                });
            }
            _ => u.go("View evidence", 2, |_| {}),
        }
        u.group("Tour controls");
        u.button("Back", move |s| s.choose(i.saturating_sub(1)));
        u.button("Next stop", move |s| s.choose(i + 1));
        u.button(
            if self.takeover {
                "Resume tour"
            } else {
                "Take over"
            },
            |s| {
                s.takeover = !s.takeover;
                if s.takeover {
                    s.old_view = Some(s.stop)
                } else if let Some(old) = s.old_view.take() {
                    s.choose(old as usize)
                }
            },
        );
        if i > 0 {
            u.button("Load earlier steps", Self::prepare);
        }
        u.button(
            if self.quiet {
                "Enable sound"
            } else {
                "Mute sound"
            },
            |s| s.quiet = !s.quiet,
        );
        u.hint(if self.takeover{"Explore any stop through Index. Resume returns to this bookmark with your edits."}else{"Use the Index to skip ahead. Load earlier steps for a recorded starting point. Undo reverses a single edit."});
        u.preset(name);
        u.chart("The porch light    /    Porto Alegre",self.scene(),"Repair tour",format!("Stop {} · {name}   ·   {}   ·   {} receipt   ·   {}\n{}",i+1,if self.lit{"Visit passed"}else{"Awaiting visit"},u8::from(self.received),if self.request.done{"Done"}else{"Open"},self.status),if self.prepared{"Practice · sample steps loaded. No transfers leave this workspace."}else{"Practice · manual steps. Each stop works here. Review a full preset for a separate private copy."});
    }
    fn index_page(&self, u: &mut Screen<Self>) {
        u.group("Find a stop");
        u.input("Feature search", &self.query, "Find", |s, q| {
            s.query = q.to_lowercase()
        });
        u.button("Clear search", |s| s.query.clear());
        let mut a = Art::new();
        let mut count = 0;
        for (i, (name, _, desc)) in STOPS.iter().enumerate() {
            let keywords = [
                "map globe zoom house",
                "site door survey",
                "port industry manufacturing supply chain",
                "physics crystal thermal materials",
                "electronics sensor circuit",
                "controller AI learning",
                "app UI Fiote hand",
                "rig animation lynx gravity",
                "record book calendar project",
            ][i];
            if !format!("{name} {desc} {keywords}")
                .to_lowercase()
                .contains(&self.query.to_lowercase())
            {
                continue;
            }
            u.go(name, 0, move |s| s.choose(i));
            let y = 30. + count as f64 * 32.;
            a.circle(21., y - 6., 6., if i == self.index() { GOLD } else { MINT });
            a.text(43., y, name, WHITE, 16);
            a.text(166., y, keywords, DIM, 15);
            count += 1;
        }
        u.group("Original Laboratory");
        look::button(u.w, u.row, "Open playground", crate::driver::showoff::open);
        for n in ["Domains", "Laboratory", "Time Castle", "Lynx"] {
            u.tool(n);
        }
        let noun = if count == 1 { "stop" } else { "stops" };
        u.chart(
            "Nine stops    /    One request",
            a,
            "Index",
            format!("{count} {noun}   ·   Current {}", STOPS[self.index()].0),
            "Open playground for the original physics Area, map, sculpture, shader and bracket room. Return through Workspaces.",
        );
    }
    fn proof(&self, u: &mut Screen<Self>) {
        u.group("Work order    /    Porch 01");
        u.go("Return to visit", 0, |s| s.choose(7));
        u.go("Review closure", 0, |s| s.choose(8));
        u.tool("Time Castle");
        u.tool("Calendar");
        u.preset("Desk");
        let mut a = Art::new();
        for (i, (title, passed)) in [
            ("Location bookmarked", self.bookmark),
            ("Door reachable", self.walk()),
            ("TW80-001 received", self.received),
            ("Bracket pinned", self.bracket),
            ("Return wired", self.jumper),
            ("Fresh controller", self.rule && !self.stale),
            ("Independent controls", self.paired),
            ("Visitor trial", self.lit),
            (
                "Closed with evidence",
                self.request.done && self.request.evidence,
            ),
        ]
        .iter()
        .enumerate()
        {
            let y = 30. + i as f64 * 32.;
            a.text(24., y, title, WHITE, 16);
            a.rect(
                274.,
                y - 12.,
                if *passed { 189. } else { 7. },
                9.,
                if *passed { MINT } else { RED },
            );
            a.text(482., y, if *passed { "passed" } else { "pending" }, DIM, 15);
        }
        u.chart("Evidence    /    One practice receipt",a,"Evidence",format!("Open repairs {}   ·   {} successful visits   ·   {}\n{}",usize::from(self.request.matches().unwrap_or(false)),self.passes,if self.request.done{"Done"}else{"Open"},if self.request.done{"Day 1 · 15 minutes · test and receipt attached"}else{"Close the request from Desk after a successful visit."}),"Changing a prerequisite invalidates the current trial. The original streetlight stays installed during the repair.");
    }
}
impl Lesson for Tour {
    const NAME: &'static str = "Showoff";
    const TABS: &'static [&'static str] = &["Tour", "Index", "Evidence"];
    fn cue(&self, before: &Self, _page: usize) -> bool {
        !self.quiet && self.passes > before.passes
    }
    fn show(&self, u: &mut Screen<Self>) {
        match u.page {
            0 => self.tour(u),
            1 => self.index_page(u),
            _ => self.proof(u),
        }
    }
}
#[test]
fn repeated_transfer_and_second_visit() {
    let mut t = Tour::default();
    for i in 0..9 {
        t.choose(i);
        t.perform();
        if i == 2 {
            t.perform();
        }
    }
    assert!(t.request.done && t.received && t.request.evidence);
    t.door = 6;
    t.trials();
    assert!(!t.lit && !t.request.done);
    t.x = 6;
    t.trials();
    assert!(t.lit);
    t.stale = true;
    t.trials();
    assert!(!t.lit);
    t.stale = false;
    t.miss = true;
    t.trials();
    assert!(!t.lit);
    let mut sample = Tour::default();
    sample.choose(8);
    sample.prepare();
    sample.perform();
    assert!(sample.request.done);
}
