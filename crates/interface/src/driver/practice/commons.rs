use super::*;

const DEMAND: usize = 120;
#[derive(Serialize, Deserialize, Clone, PartialEq, Default)]
#[serde(default)]
pub(super) struct Order {
    day: u8,
    delay: bool,
    local: u8,
    late: bool,
    slow: bool,
    absent: bool,
    customs: bool,
    chip: bool,
    bad: bool,
    price_missing: bool,
    truck: bool,
    serial: u8,
    recall: bool,
    repair: bool,
    assigned: bool,
    role: u8,
    dispatch: bool,
    offline: bool,
    accepted: bool,
    published: bool,
    released: bool,
    posted: bool,
    revoked: bool,
    task: bool,
    notice: String,
    site: u8,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Lot {
    Original,
    Local,
    Ocean,
}
impl Lot {
    fn name(self) -> &'static str {
        match self {
            Self::Original => "B40 · Canoas",
            Self::Local => "PR · Curitiba",
            Self::Ocean => "TW80 · Kaohsiung",
        }
    }
}
#[derive(Clone, Copy)]
struct Unit {
    day: usize,
    truck: usize,
    lot: Lot,
}
#[derive(Default)]
struct Plan {
    units: Vec<Unit>,
    free: [usize; 3],
    output: [usize; 25],
    bins: [usize; 25],
    idle: Option<usize>,
}
impl Plan {
    fn received(&self, day: usize) -> usize {
        self.units.iter().filter(|l| l.day < day).count()
    }
    fn last(&self) -> String {
        self.units
            .get(DEMAND - 1)
            .map_or("pending".into(), |l| format!("day {}", l.day + 1))
    }
    fn spare(&self) -> usize {
        self.free.iter().sum()
    }
    fn recall(&self, lot: Lot) -> String {
        let matching = |u: &Unit| u.lot == lot;
        match (
            self.units.iter().position(matching),
            self.units.iter().rposition(matching),
        ) {
            (Some(i), Some(j)) => format!("L{:03}–L{:03}", i + 1, j + 1),
            _ => "No installed lamps".into(),
        }
    }
}

impl Order {
    fn local(&self) -> usize {
        match self.local {
            40 => 40,
            80 => 80,
            _ => 0,
        }
    }
    fn day(&self) -> usize {
        self.day.clamp(1, 24) as usize
    }
    fn eta(&self) -> usize {
        if self.delay { 14 } else { 6 }
    }
    fn plan(&self) -> Plan {
        let mut p = Plan {
            free: [40, 0, 0],
            ..Plan::default()
        };
        let mut truck = 0;
        let limit = if self.slow {
            10
        } else if self.absent {
            12
        } else {
            20
        };
        for day in 1..=24 {
            if day == self.eta() && !self.customs {
                p.free[2] += 80
            }
            if day == if self.late { 9 } else { 8 } {
                p.free[1] += self.local()
            }
            let ready = p.free.iter().sum::<usize>();
            if day >= 4 && p.units.len() < DEMAND {
                let n = limit.min(ready).min(DEMAND - p.units.len());
                if n == 0 {
                    p.idle.get_or_insert(day);
                } else {
                    truck += 1;
                }
                for _ in 0..n {
                    let k = p.free.iter().position(|q| *q > 0).unwrap();
                    p.free[k] -= 1;
                    p.units.push(Unit {
                        day,
                        truck,
                        lot: [Lot::Original, Lot::Local, Lot::Ocean][k],
                    });
                }
                p.output[day] = n;
            }
            p.bins[day] = p.free.iter().sum();
        }
        p
    }
    fn buy(&mut self, n: u8) {
        if n > 0
            && let Err(e) = crate::driver::ailuros_project::workshop::check_module(self.bad, true)
        {
            self.notice = format!("Rejected · {e}");
            return;
        }
        self.notice = if n == 0 {
            self.local = 0;
            "Keep TW80 at sea. No local commitment."
        } else if self.day() > 2 {
            "Offer expired after day 2. Rewind before branching."
        } else if self.price_missing {
            "Missing price evidence."
        } else if self.truck {
            "The truck is already reserved for another order."
        } else if n > 80 {
            "Only 80 compatible boards are available."
        } else if self.local == n {
            "Already reserved. No duplicate charge."
        } else {
            self.local = n;
            "Practice reservation · B43 revision 3 · R$65 each."
        }
        .into();
        self.repair = false;
        self.assigned = false;
    }
    fn receipt(&self, city: bool) -> (usize, usize) {
        if !self.dispatch || !(self.published || city && self.accepted) {
            (0, 0)
        } else if self.released {
            (20, 0)
        } else {
            (18, 2)
        }
    }
    fn replay(&mut self) {
        if self.offline {
            self.notice = "City offline · receipt queued.".into()
        } else if self.accepted && self.dispatch {
            self.published = true;
            self.notice = "T01 · one receipt · replay acknowledged.".into()
        } else {
            self.notice = "Record a receipt in the city first.".into()
        }
    }
    fn summary(&self, p: &Plan) -> String {
        let ontime = p.received(12);
        let idle = p.idle.map_or("no idle shift".into(), |d| {
            format!("first idle shift day {d}")
        });
        format!(
            "{ontime} / 120 by day 12   ·   Last delivery {}   ·   R${} extra\n{} spare boards   ·   {idle}   ·   {} delivered by day {}",
            p.last(),
            65 * self.local(),
            p.spare(),
            p.received(self.day()),
            self.day()
        )
    }
    fn world(&self, u: &mut Screen<Self>, p: &Plan) {
        u.group("PO-120    /    Vessel");
        u.button(
            if self.delay {
                "Restore sailing"
            } else {
                "Delay 8 days"
            },
            |s| {
                s.delay = !s.delay;
                s.notice.clear()
            },
        );
        u.go(&format!("Why {}?", p.received(12)), 1, |s| {
            s.day = s.plan().idle.unwrap_or(6) as u8
        });
        u.go("Compare offers", 2, |s| s.day = 1);
        u.group("Port of Rio Grande");
        u.button(
            if self.customs {
                "Pass inspection"
            } else {
                "Hold inspection"
            },
            |s| s.customs = !s.customs,
        );
        u.button("Select port", |s| s.day = (s.eta() - 2) as u8);
        let eta = self.eta();
        let d = self.day();
        let custody = if d + 2 < eta {
            "At sea · forwarder"
        } else if d + 2 == eta {
            "Unloading · terminal"
        } else if d < eta {
            "Customs and road · haulier"
        } else if self.customs {
            "Inspection hold · 80 in quarantine"
        } else {
            "Released · Canoas"
        };
        u.hint(&format!("TW80   /   {custody}\nDischarge day {}   ·   Truck day {}\nPromised day 6   ·   Arrival day {eta}",eta-2,eta-1));
        u.group("Supply risk");
        u.button(
            if self.chip {
                "Reopen chip plant"
            } else {
                "Close chip plant"
            },
            |s| s.chip = !s.chip,
        );
        u.hint(if self.chip {
            "Both suppliers use IC7. Future board runs stop. Existing lots remain available."
        } else {
            "IC7 supplies both Kaohsiung and Curitiba. The prepaid cargo remains on order."
        });
        let mut a = Art::new();
        a.path("M20 88 L50 56 122 43 151 62 123 85 125 119 146 157 178 184 160 226 128 280 115 244 119 196 96 174 101 149 70 117 40 116 Z M218 97 L234 63 290 65 334 39 417 51 510 34 591 64 545 103 506 107 496 157 456 136 425 164 386 104 343 124 310 119 303 150 270 183 257 218 226 177 201 134 Z M496 231 L553 203 596 219 603 252 557 255 527 240 Z","#274756","#386071",1.);
        let c = if self.delay { RED } else { MINT };
        a.path("M518 110 Q398 302 151 233", "none", c, 2.8);
        a.line(151., 233., 139., 209., SKY, 3.);
        a.line(
            109.,
            169.,
            139.,
            209.,
            if self.local() > 0 { GOLD } else { DIM },
            2.,
        );
        a.line(139., 209., 166., 209., MINT, 3.);
        let t = ((d - 1) as f64 / (eta - 3) as f64).min(1.);
        let x = 518. * (1. - t).powi(2) + 2. * (1. - t) * t * 398. + 151. * t * t;
        let y = 110. * (1. - t).powi(2) + 2. * (1. - t) * t * 302. + 233. * t * t;
        a.path(&format!("M{} {y} h38 l-8 9 h-24 Z", x - 19.), WHITE, BG, 1.);
        for i in 0..3 {
            a.rect(
                x - 13. + i as f64 * 9.,
                y - 8.,
                8.,
                7.,
                [MINT, GOLD, RED][i],
            );
        }
        for (x, y, l) in [
            (518., 110., "Kaohsiung"),
            (109., 169., "Curitiba"),
            (139., 209., "Canoas"),
            (151., 233., "Rio Grande"),
            (432., 72., "IC7"),
        ] {
            a.circle(x, y, 5., GOLD);
            a.label(x + 9., y - 6., l);
        }
        a.text(
            20.,
            27.,
            "PACIFIC    /    TW80     •     80 × B43",
            WHITE,
            16,
        );
        a.text(20., 292., "PORTO ALEGRE", MINT, 13);
        a.text(341., 290., &format!("Day {d}    /    {custody}"), c, 14);
        a.bar(20., 303., 610., 5., p.received(d) as f64 / 120., MINT);
        u.chart("World    /    Port to plant",a,"Order forecast",self.summary(p),"Practice forecast in one local clock. Scrub the day below. A promise or a departure cannot satisfy a receipt.");
    }
    fn factory(&self, u: &mut Screen<Self>, p: &Plan) {
        let d = self.day();
        let made = p.received(d + 1);
        let left = DEMAND - made;
        u.group("Canoas    /    Shift");
        u.button(
            if self.slow {
                "Restore rack"
            } else {
                "Halve test rack"
            },
            |s| s.slow = !s.slow,
        );
        u.button(
            if self.absent {
                "Return worker"
            } else {
                "One assembler"
            },
            |s| s.absent = !s.absent,
        );
        u.button("Day 6", |s| s.day = 6);
        u.button("Day 8", |s| s.day = 8);
        u.go("Inspect L057", 3, |s| s.serial = 57);
        u.group("Kit balance");
        u.hint(&format!("{} free boards · {left} LED modules\n{left} housings and lenses · {} m cable\n{made} complete · {} m cable used",p.bins[d],left*2,made*2));
        u.hint("Antofagasta copper → Paraná wire mill\nCaxias do Sul recycled castings\nShenzhen LEDs → Curitiba lenses\nOne board, module, housing and lens per light, plus two metres of cable.");
        let mut a = Art::new();
        let cap = if self.slow { 10 } else { 20 };
        let assembly = if self.absent { 12 } else { 24 };
        let status = if d < 4 {
            "Line starts on day 4"
        } else if left == 0 && p.output[d] == 0 {
            "Order complete"
        } else if p.output[d] == 0 {
            "Blocked · no inspected boards"
        } else if self.slow {
            "Test rack limits the line"
        } else if self.absent {
            "Assembly limits the line"
        } else {
            "Test and truck at capacity"
        };
        a.text(
            16.,
            27.,
            &format!("D{d:02}    /    {status}"),
            if p.output[d] == 0 { GOLD } else { MINT },
            17,
        );
        for (i, (name, n)) in [
            ("Receiving", p.bins[d] + p.output[d]),
            ("Assembly", assembly),
            ("Test", cap),
            ("Truck", 20),
        ]
        .into_iter()
        .enumerate()
        {
            let x = 17. + i as f64 * 156.;
            a.rect(x, 50., 139., 100., PANEL);
            a.label(x + 12., 73., name);
            a.text(
                x + 12.,
                107.,
                &format!("{n}"),
                if n == 0 { RED } else { WHITE },
                26,
            );
            for k in 0..4 {
                a.rect(
                    x + 12. + 29. * k as f64,
                    122.,
                    24.,
                    14.,
                    if n > k * 5 { MINT } else { BG },
                );
            }
            if i < 3 {
                a.line(x + 139., 100., x + 156., 100., GOLD, 2.);
            }
        }
        a.text(
            16.,
            185.,
            "DISPATCH PER SHIFT     /     dotted deadline at day 12",
            DIM,
            13,
        );
        for j in 1..=24 {
            let x = 17. + 25.7 * (j - 1) as f64;
            let h = p.output[j] as f64 * 3.6;
            a.rect(
                x,
                276. - h,
                18.,
                h.max(2.),
                if d == j {
                    GOLD
                } else if j < 12 {
                    MINT
                } else {
                    SKY
                },
            );
            if j % 2 == 0 {
                a.text(x, 298., &j.to_string(), DIM, 12);
            }
            if j == 12 {
                a.raw(&format!(
                    r#"<path d="M{x} 195v109" stroke="{RED}" stroke-dasharray="4 4"/>"#
                ));
            }
        }
        u.chart(&format!("Day {d}    /    {} lamps out",p.output[d]),a,"Order forecast",self.summary(p),"No buffers. Release the smallest of staffed capacity, complete kits, tests, truck spaces and open demand. Trucks arrive next morning.");
    }
}
impl Order {
    fn offers(&self, u: &mut Screen<Self>, p: &Plan) {
        u.group("Reserve before day 3");
        u.button("Wait", |s| s.buy(0));
        u.button("Buy 40", |s| s.buy(40));
        u.button("Buy 80", |s| s.buy(80));
        u.button(
            if self.late {
                "Day 8 arrival"
            } else {
                "Slip to day 9"
            },
            |s| s.late = !s.late,
        );
        u.button("Return to day 1", |s| s.day = 1);
        u.group("Test a refusal");
        u.button(if self.bad { "Use B43" } else { "Wrong pinout" }, |s| {
            s.bad = !s.bad
        });
        u.button("Request 81", |s| s.buy(81));
        u.button(
            if self.price_missing {
                "Restore quote"
            } else {
                "No quote"
            },
            |s| s.price_missing = !s.price_missing,
        );
        u.button(
            if self.truck {
                "Free lorry"
            } else {
                "Reserve lorry"
            },
            |s| s.truck = !s.truck,
        );
        u.button("Miss cutoff", |s| s.day = 3);
        if !self.notice.is_empty() {
            u.hint(&self.notice);
        }
        u.group("Surplus after production");
        u.button("Reserve for repairs", |s| {
            if s.plan().spare() > 0 && !s.assigned {
                s.assigned = true;
                s.notice = "Spare boards assigned to repair stock.".into()
            } else {
                s.notice = "No free boards to reserve twice.".into()
            }
        });
        let mut a = Art::new();
        a.label(15., 27., "Delay scenarios    /    confirmed by deadline");
        a.label(473., 27., "Last truck   ·   Cash");
        for (i, (name, n)) in [("Sailing", 0), ("Wait", 0), ("Split", 40), ("Replace", 80)]
            .into_iter()
            .enumerate()
        {
            let trial = Self {
                local: n,
                delay: i > 0,
                ..self.clone()
            }
            .plan();
            let y = 48. + i as f64 * 58.;
            let chosen = (i == 0 && !self.delay && self.local() == 0)
                || (i > 0 && self.delay && self.local() == n as usize);
            a.text(15., y + 19., name, if chosen { MINT } else { WHITE }, 15);
            a.bar(
                102.,
                y,
                283.,
                23.,
                trial.received(12) as f64 / 120.,
                if chosen { MINT } else { SKY },
            );
            a.label(398., y + 17., &trial.received(12).to_string());
            a.label(
                473.,
                y + 17.,
                &format!("{}   ·   R${}", trial.last(), n as usize * 65),
            );
            a.text(
                102.,
                y + 42.,
                &format!(
                    "{} spare   /   {} received by day {}",
                    trial.spare(),
                    trial.received(self.day()),
                    self.day()
                ),
                DIM,
                12,
            );
        }
        a.text(
            15.,
            300.,
            &format!(
                "Curitiba    ·    {} reserved    ·    {} available for a second order",
                self.local(),
                if self.assigned { 0 } else { p.spare() }
            ),
            GOLD,
            15,
        );
        u.chart("Local offer    /    R$65 per board",a,"Order forecast",self.summary(p),"Branch from day 1. Terms affect new offers only. Every branch keeps the prepaid international shipment.");
    }
    fn trace(&self, u: &mut Screen<Self>, p: &Plan) {
        let serial = if self.serial == 0 {
            57
        } else {
            self.serial.min(120)
        } as usize;
        u.group("Serialized lamp");
        u.input("Serial", &serial.to_string(), "Find lamp", |s, id| {
            if let Ok(n @ 1..=120) = id.trim_start_matches('L').parse::<u8>() {
                s.serial = n
            }
        });
        for n in [20, 41, 57, 120] {
            u.button(&format!("L{n:03}"), move |s| s.serial = n);
        }
        u.group("Quality desk");
        u.button(
            if self.recall {
                "Lift recall"
            } else {
                "Flag board lot"
            },
            |s| {
                s.recall = !s.recall;
                s.repair = false
            },
        );
        u.button("Replace L057 board", |s| {
            if s.local() == 80 && s.delay && s.recall && !s.customs && !s.assigned {
                s.repair = true;
                s.notice =
                    "R057 · fitted one inspected TW80 board. Keep the old board for recovery."
                        .into();
            } else {
                s.notice = "Reserve a spare from TW80 after flagging the local lot first.".into();
            }
        });
        u.button("Original sailing", |s| {
            s.local = 0;
            s.delay = false;
            s.repair = false;
            s.recall = false;
        });
        u.hint(&self.notice);
        u.tool("Ailuros workbench");
        u.preset("Ailuros");
        let mut a = Art::new();
        a.line(149., 135., 149., 302., DIM, 12.);
        a.line(149., 165., 230., 119., DIM, 8.);
        a.path("M53 56 L102 24 H222 L272 56 Z", "#587995", SKY, 2.);
        a.rect(78., 87., 167., 28., "#19665e");
        for i in 0..8 {
            a.rect(
                86. + 20. * i as f64,
                91.,
                11.,
                8.,
                if self.recall { RED } else { GOLD },
            );
        }
        for i in 0..6 {
            a.circle(98. + 26. * i as f64, 146., 8., GOLD);
        }
        a.path("M61 181 Q155 241 262 181 Z", "#a1eced", SKY, 2.);
        for (i, t) in [
            "Housing   /   Al",
            "U1   /   B43 @ 3",
            "LED   /   1",
            "Lens   /   1",
            "Cable   /   2 m",
        ]
        .into_iter()
        .enumerate()
        {
            let y = [45., 100., 146., 191., 266.][i];
            a.label(321., y, t);
            a.line(
                [265., 253., 249., 268., 157.][i],
                y - 4.,
                308.,
                y - 4.,
                DIM,
                1.,
            );
        }
        let status = if let Some(lamp) = p.units.get(serial - 1) {
            let lot = lamp.lot;
            a.text(
                320.,
                73.,
                lot.name(),
                if self.recall { RED } else { MINT },
                16,
            );
            a.text(
                320.,
                227.,
                &format!("T{:02}   ·   Canoas → Porto Alegre", lamp.truck),
                SKY,
                16,
            );
            let inspection = if self.recall {
                format!(
                    "Inspect {} · {} free boards held",
                    p.recall(lot),
                    p.free[lot as usize]
                )
            } else {
                "Incoming check and rack passed".to_owned()
            };
            format!(
                "L{serial:03}   ·   {}   ·   shift day {}   ·   truck {}   ·   receipt day {}\n{inspection}",
                lot.name(),
                lamp.day,
                lamp.truck,
                lamp.day + 1
            )
        } else {
            format!("L{serial:03}   ·   waiting for a compatible board")
        };
        u.chart("Component genealogy    /    PO-120",a,"Lamp record",status,"Each serial keeps the original truck and receipt. A later repair creates new evidence without changing that history.");
    }
    fn receipts(&self, u: &mut Screen<Self>) {
        u.group("Canoas    /    Operator");
        u.button("Dispatch 20", |s| {
            s.dispatch = true;
            s.day = 4;
            s.notice = "T01 · 20 handed to carrier.".into()
        });
        u.group("City    /    Recipient");
        u.button(
            if self.offline {
                "Reconnect"
            } else {
                "Disconnect city"
            },
            |s| s.offline = !s.offline,
        );
        u.button("Accept 18 · hold 2", |s| {
            if !s.dispatch {
                s.notice = "Dispatch T01 first.".into();
                return;
            }
            s.accepted = true;
            s.day = 5;
            s.published |= !s.offline;
            s.notice = "T01 · receipt R01 recorded once.".into()
        });
        u.button("Replay receipt", Self::replay);
        u.button("Release 2", |s| {
            if s.published && !s.offline {
                s.released = true;
                s.notice = "Inspection passed. Settled 20.".into();
            } else {
                s.notice = "Reconcile receipt R01 before release.".into();
            }
        });
        u.hint(&self.notice);
        u.group("Other exercises");
        u.tool("Transfer Castle");
        u.tool("Sync Castle");
        let mut a = Art::new();
        for j in 0..2 {
            let x = 18. + j as f64 * 329.;
            a.rect(x, 40., 285., 222., PANEL);
            let (done, held) = self.receipt(j == 1);
            a.text(
                x + 16.,
                74.,
                if j == 0 {
                    "FACTORY    /    T01"
                } else {
                    "CITY    /    R01"
                },
                DIM,
                14,
            );
            for k in 0..20 {
                a.rect(
                    x + 16. + 25. * (k % 10) as f64,
                    94. + 26. * (k / 10) as f64,
                    20.,
                    20.,
                    if k < done {
                        MINT
                    } else if k < done + held {
                        RED
                    } else if self.dispatch {
                        GOLD
                    } else {
                        BG
                    },
                );
            }
            a.text(
                x + 16.,
                185.,
                &format!("{done} accepted    ·    {held} held"),
                WHITE,
                20,
            );
            a.text(
                x + 16.,
                223.,
                &format!("{} still needed", DEMAND - done),
                SKY,
                16,
            );
        }
        a.text(
            18.,
            24.,
            if self.offline {
                "OFFLINE   /   local queue"
            } else {
                "CONNECTED   /   two practice Cells"
            },
            GOLD,
            14,
        );
        a.text(
            18.,
            294.,
            "Amber   in transit            Mint   accepted            Red   awaiting inspection",
            WHITE,
            14,
        );
        let (n, h) = self.receipt(true);
        u.chart("Truck T01    /    First batch",a,"City receipt",format!("{n} accepted   ·   {h} held   ·   {} still needed   ·   Receipts {}",DEMAND-n,u8::from(self.accepted)),"These simulated Cells use the same dispatch ID. Replaying R01 merges the known receipt. Only accepted units settle the Need.");
    }
    fn people(&self, u: &mut Screen<Self>) {
        let names = ["Buyer", "Operator", "Carrier", "Recipient", "Observer"];
        let who = self.role.min(4) as usize;
        u.group("Practice perspective");
        for (i, n) in names.iter().enumerate() {
            u.button(n, move |s| s.role = i as u8);
        }
        u.button("Share delay", |s| {
            if s.role != 4 {
                s.posted = true;
                s.delay = true
            }
        });
        u.button("Revoke observer", |s| s.revoked = true);
        u.button("Review → task", |s| {
            if s.role <= 1 {
                s.task = true
            }
        });
        u.group("People and sites");
        for (i, n) in ["Tool library", "Greenhouse", "Shared rides"]
            .iter()
            .enumerate()
        {
            u.button(n, move |s| s.site = i as u8);
        }
        u.tool("Transfer Castle");
        u.tool("Sync Castle");
        let mut a = Art::new();
        let can = self.role != 4 || !self.revoked;
        let site = ["Meter loan", "Irrigation controller", "Shared van"]
            .get(self.site as usize)
            .unwrap_or(&"Meter loan");
        for (i, name) in names.iter().enumerate() {
            let x = 70. + 126. * i as f64;
            let c = if i == 4 && self.revoked {
                RED
            } else if i == who {
                GOLD
            } else {
                SKY
            };
            a.line(x, 75., 324., 162., PANEL, 4.);
            a.circle(x, 60., 17., c);
            a.label(x - 30., 30., name);
        }
        a.rect(208., 139., 231., 56., PANEL);
        a.text(
            225.,
            171.,
            if can { site } else { "Access removed" },
            MINT,
            19,
        );
        if can && self.posted {
            a.label(
                18.,
                234.,
                "Carrier   /   TW80 discharge postponed until day 12.",
            );
        }
        if who < 2 {
            a.label(
                18.,
                268.,
                &format!(
                    "Private terms   /   R${}   ·   {} local boards",
                    self.local() * 65,
                    self.local()
                ),
            );
        }
        if self.task && who < 2 {
            a.label(
                18.,
                301.,
                "Task   /   inspect substitute U1 before production",
            );
        }
        u.chart("Disclosure    /    Practice only",a,"Access",format!("{} · {}",names[who],if !can{"Observer access revoked"}else if who<2{"Terms and design review"}else{"Custody and shared updates only"}),"This is a visibility exercise inside one private copy. No external purchases, conversations or grants are created.");
    }
}
impl Lesson for Order {
    const NAME: &'static str = "Commons";
    const TABS: &'static [&'static str] =
        &["World", "Factory", "Offers", "Lamp", "Receipts", "People"];
    fn clock(&self, page: usize) -> Option<Clock> {
        (page < 4).then_some(Clock {
            label: "Day",
            first: 1,
            last: 24,
            tick: self.day() as u16,
            ms: 640,
        })
    }
    fn seek(&mut self, _: usize, tick: u16) {
        self.day = tick.clamp(1, 24) as u8
    }
    fn show(&self, u: &mut Screen<Self>) {
        let p = self.plan();
        match u.page {
            0 => self.world(u, &p),
            1 => self.factory(u, &p),
            2 => self.offers(u, &p),
            3 => self.trace(u, &p),
            4 => self.receipts(u),
            _ => self.people(u),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn forecast_balances_and_lineage() {
        for (delay, local, by, last, spare) in [
            (false, 0, 120, 10, 0),
            (true, 0, 40, 18, 0),
            (true, 40, 80, 16, 40),
            (true, 80, 120, 12, 80),
        ] {
            let o = Order {
                local,
                delay,
                ..Order::default()
            };
            let p = o.plan();
            assert_eq!(p.received(12), by);
            assert_eq!(p.units[119].day + 1, last);
            assert_eq!(p.spare(), spare);
            assert_eq!(p.units.len() + p.spare(), DEMAND + o.local());
            if local == 80 {
                let l = p.units[56];
                assert_eq!((l.lot, l.day, l.truck), (Lot::Local, 8, 3));
                assert_eq!(p.recall(Lot::Local), "L041–L120");
                assert_eq!(
                    Order {
                        slow: true,
                        ..o.clone()
                    }
                    .plan()
                    .received(12),
                    80
                );
                assert_eq!(Order { late: true, ..o }.plan().received(12), 100);
            }
        }
    }
    #[test]
    fn holds_and_duplicate_receipts() {
        let mut o = Order {
            bad: true,
            offline: true,
            dispatch: true,
            accepted: true,
            ..Default::default()
        };
        o.buy(80);
        assert_eq!(o.local(), 0);
        o.replay();
        assert_eq!(o.receipt(false), (0, 0));
        o.offline = false;
        for _ in 0..2 {
            o.replay();
            assert_eq!(o.receipt(false), (18, 2));
        }
        o.released = true;
        assert_eq!(o.receipt(true), (20, 0));
    }
}

pub(super) fn spare() -> Option<String> {
    let p = Order {
        delay: true,
        local: 80,
        ..Default::default()
    }
    .plan();
    let lamp = p.units.get(56)?;
    (p.free[2] > 0 && lamp.lot == Lot::Local).then(|| {
        format!(
            "L057 · {} · T{:02} · day {}. Repair board TW80-001.",
            lamp.lot.name(),
            lamp.truck,
            lamp.day + 1
        )
    })
}
