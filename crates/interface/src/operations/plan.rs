//! The accepted operational base, its ledger, and scenarios over it (D13.4).
//!
//! A [`Plan`] declares stocks (one resource at one location), production lines, dated events
//! (receipts and orders), what supplies or consumes what, and the prices a delay costs. The
//! [`Accepted`] base owns the plan and the accepted ledger: balanced postings, one movement per
//! stock's opening balance. A scenario reads the base through a [`Snapshot`], a read-only handle
//! on the shared plan, and keeps only its own changes ([`Scenario`]): branching costs its changes,
//! comparing is a diff, and discarding drops them. Nothing a scenario holds can write the
//! ledger; its evaluator gets the snapshot and a [`Proposals`] sink, which can only collect
//! proposals for a person to review.

use std::collections::BTreeMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use super::calendar::Calendar;
use super::quantity::{Q, trimmed};

/// A stock's index in [`Plan::stocks`].
pub type KeyId = usize;
/// An event's index in [`Plan::events`].
pub type EventId = usize;

/// The unit a stock is counted in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Kilogram,
    Piece,
}

impl Unit {
    /// `q` of this unit as shown: kilograms in tonnes ("43 t"), pieces as a count ("17 pc").
    pub fn show(self, q: Q) -> String {
        match self {
            Unit::Kilogram => match q.over(Q::int(1_000)) {
                Some(t) => format!("{} t", trimmed(t.fixed(3))),
                None => "? t".to_string(),
            },
            Unit::Piece => format!("{} pc", trimmed(q.fixed(3))),
        }
    }
}

/// A declared range: the lowest, the nominal and the highest value (D13.9).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Range {
    pub low: Q,
    pub nominal: Q,
    pub high: Q,
}

impl Range {
    pub fn exact(v: Q) -> Range {
        Range {
            low: v,
            nominal: v,
            high: v,
        }
    }
}

/// A declared range of whole days.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Days {
    pub low: u32,
    pub nominal: u32,
    pub high: u32,
}

impl Days {
    pub fn at(self, corner: Corner) -> u32 {
        match corner {
            Corner::Earliest => self.low,
            Corner::Nominal => self.nominal,
            Corner::Latest => self.high,
        }
    }
}

/// Which bound of every declared range a sweep takes: the nominal values, or the bounds that
/// give the earliest or the latest outcomes (D13.9: intervals, no probabilities).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Corner {
    Earliest,
    Nominal,
    Latest,
}

impl Corner {
    /// A consumption-like value: less is earlier.
    pub fn draw(self, r: Range) -> Q {
        match self {
            Corner::Earliest => r.low,
            Corner::Nominal => r.nominal,
            Corner::Latest => r.high,
        }
    }

    /// A yield-like value: more is earlier.
    pub fn yields(self, r: Range) -> Q {
        match self {
            Corner::Earliest => r.high,
            Corner::Nominal => r.nominal,
            Corner::Latest => r.low,
        }
    }
}

/// One resource at one location.
#[derive(Clone, Debug, PartialEq)]
pub struct Stock {
    pub resource: String,
    pub location: String,
    pub unit: Unit,
    /// On hand at the plan's start, in whole units.
    pub opening: Q,
    /// Consumption per working day other than a line's, declared as a range.
    pub draw: Range,
}

impl Stock {
    pub fn name(&self) -> String {
        format!("{} at {}", self.resource, self.location)
    }
}

/// A production line: it draws its input and makes its output on working days while its input
/// lasts.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub name: String,
    pub input: KeyId,
    pub output: KeyId,
    /// Output per working day, in the output's unit.
    pub output_per_day: Q,
    /// Output per unit of input, declared as a range.
    pub yields: Range,
    /// What a working day standing idle costs, in minor currency units; `None`: not declared.
    pub idle_cost: Option<Q>,
}

/// What an event does to its stock.
#[derive(Clone, Debug, PartialEq)]
pub enum What {
    /// `quantity` received from `from`.
    Receipt { quantity: Q, from: String },
    /// `quantity` picked for `to`, leaving no earlier than the event's day; `transport` working
    /// days to the customer (`None`: not declared), due there on calendar day `due`; `penalty`
    /// per working day late, in minor currency units (`None`: not declared).
    Order {
        quantity: Q,
        to: String,
        transport: Option<u32>,
        due: u32,
        penalty: Option<Q>,
    },
}

/// A dated event on one stock.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub name: String,
    pub key: KeyId,
    /// The calendar day it is planned for.
    pub day: u32,
    pub what: What,
}

/// A node of the pegging graph (D13.6).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Node {
    Event(EventId),
    Stock(KeyId),
    Line(usize),
}

/// What a relation means (R0972). Only supplying and consuming carry a quantity; a relation
/// that merely relates propagates nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Meaning {
    Supplies,
    Consumes,
    Relates,
}

/// One edge of the pegging graph: `from` supplies, feeds or relates to `to`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Relation {
    pub from: Node,
    pub to: Node,
    pub meaning: Meaning,
}

/// Another source that could stand in for a stock's supply.
#[derive(Clone, Debug, PartialEq)]
pub struct Substitute {
    pub name: String,
    pub key: KeyId,
    /// Qualified for the stock's use; an unqualified source is never counted.
    pub qualified: bool,
    /// What it could supply; `None`: withheld by its owner (a private input).
    pub quantity: Option<Q>,
}

/// The accepted operational plan.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub calendar: Calendar,
    pub stocks: Vec<Stock>,
    pub lines: Vec<Line>,
    pub events: Vec<Event>,
    pub relations: Vec<Relation>,
    pub substitutes: Vec<Substitute>,
    /// The working days the calculation looks ahead.
    pub horizon: u32,
    /// The currency of every price.
    pub currency: String,
}

impl Plan {
    /// Checks what the calculation needs: every index in range, whole opening balances, a
    /// stock feeding or fed by at most one line and never both, orders only on a line's output.
    pub fn check(&self) -> Result<(), String> {
        if self.horizon == 0 {
            return Err("the plan looks no working day ahead".into());
        }
        let stocks = self.stocks.len();
        for s in &self.stocks {
            if s.opening.whole().is_none_or(|v| v < 0) {
                return Err(format!("{} opens with no whole balance", s.name()));
            }
            if !(s.draw.low <= s.draw.nominal && s.draw.nominal <= s.draw.high)
                || s.draw.low < Q::ZERO
            {
                return Err(format!("{}'s consumption range is not ordered", s.name()));
            }
        }
        for (i, l) in self.lines.iter().enumerate() {
            if l.input >= stocks || l.output >= stocks || l.input == l.output {
                return Err(format!("{} names no stock", l.name));
            }
            if !l.output_per_day.is_positive()
                || !l.yields.low.is_positive()
                || !(l.yields.low <= l.yields.nominal && l.yields.nominal <= l.yields.high)
            {
                return Err(format!("{}'s rate or yield is not declared", l.name));
            }
            let chained = self.lines.iter().enumerate().any(|(j, m)| {
                i != j
                    && (m.input == l.input
                        || m.output == l.output
                        || m.input == l.output
                        || m.output == l.input)
            });
            if chained {
                return Err(format!(
                    "{} shares a stock with another line: chained lines are outside this \
                     bounded calculation",
                    l.name
                ));
            }
        }
        for e in &self.events {
            if e.key >= stocks {
                return Err(format!("{} names no stock", e.name));
            }
            let output = self.lines.iter().any(|l| l.output == e.key);
            match &e.what {
                What::Receipt { quantity, .. } if !quantity.is_positive() || output => {
                    return Err(format!(
                        "{} receives nothing, or into a line's output",
                        e.name
                    ));
                }
                What::Order { quantity, .. } if !quantity.is_positive() || !output => {
                    return Err(format!(
                        "{} picks nothing, or not from a line's output",
                        e.name
                    ));
                }
                _ => {}
            }
        }
        let node_ok = |n: Node| match n {
            Node::Event(e) => e < self.events.len(),
            Node::Stock(k) => k < stocks,
            Node::Line(l) => l < self.lines.len(),
        };
        if self
            .relations
            .iter()
            .any(|r| !node_ok(r.from) || !node_ok(r.to))
            || self.substitutes.iter().any(|s| s.key >= stocks)
        {
            return Err("a relation or a substitute names nothing".into());
        }
        Ok(())
    }

    /// What `node` is called.
    pub fn name_of(&self, node: Node) -> String {
        match node {
            Node::Event(e) => self
                .events
                .get(e)
                .map_or_else(String::new, |e| e.name.clone()),
            Node::Stock(k) => self.stocks.get(k).map_or_else(String::new, Stock::name),
            Node::Line(l) => self
                .lines
                .get(l)
                .map_or_else(String::new, |l| l.name.clone()),
        }
    }
}

/// Where a posting puts its quantity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Bucket {
    Supplier,
    Available,
}

/// One line of a balanced movement.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Posting {
    pub movement: usize,
    pub key: KeyId,
    pub bucket: Bucket,
    pub delta: i128,
}

/// The accepted base: the plan and the accepted ledger.
#[derive(Debug)]
pub struct Accepted {
    plan: Arc<Plan>,
    ledger: Vec<Posting>,
}

impl Accepted {
    /// Accepts `plan`: each stock's opening balance is posted as one balanced movement from its
    /// supplier.
    pub fn new(plan: Plan) -> Result<Accepted, String> {
        plan.check()?;
        let mut ledger = Vec::new();
        for (key, s) in plan.stocks.iter().enumerate() {
            let q = s.opening.whole().unwrap_or(0);
            let back = q.checked_neg().ok_or("an opening balance is too large")?;
            ledger.push(Posting {
                movement: key,
                key,
                bucket: Bucket::Supplier,
                delta: back,
            });
            ledger.push(Posting {
                movement: key,
                key,
                bucket: Bucket::Available,
                delta: q,
            });
        }
        Ok(Accepted {
            plan: Arc::new(plan),
            ledger,
        })
    }

    /// A read-only handle on the accepted plan, shared, not copied.
    pub fn snapshot(&self) -> Snapshot {
        Snapshot(Arc::clone(&self.plan))
    }

    /// What the ledger holds: movements, postings, the sum of every posting (zero when
    /// balanced) and its revision, a digest of every posting in order.
    pub fn inspect(&self) -> Ledger {
        let mut h = DefaultHasher::new();
        self.ledger.hash(&mut h);
        let mut movements: Vec<usize> = self.ledger.iter().map(|p| p.movement).collect();
        movements.dedup();
        Ledger {
            movements: movements.len(),
            postings: self.ledger.len(),
            sum: self
                .ledger
                .iter()
                .try_fold(0i128, |sum, p| sum.checked_add(p.delta)),
            available: self
                .ledger
                .iter()
                .filter(|p| p.bucket == Bucket::Available && p.key < self.plan.stocks.len())
                .try_fold(0i128, |sum, p| sum.checked_add(p.delta)),
            revision: h.finish(),
        }
    }
}

/// What the accepted ledger holds, as inspected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ledger {
    pub movements: usize,
    pub postings: usize,
    /// The sum of every posting: zero for a balanced ledger; `None` on overflow.
    pub sum: Option<i128>,
    /// The sum of what is available, every stock together.
    pub available: Option<i128>,
    pub revision: u64,
}

impl Ledger {
    pub fn line(&self) -> String {
        let sum = self.sum.map_or_else(|| "?".to_string(), |s| s.to_string());
        let available = self
            .available
            .map_or_else(|| "?".to_string(), |s| s.to_string());
        format!(
            "{} movements, {} postings, sum {sum}, {available} units available · revision {:016x}",
            self.movements, self.postings, self.revision
        )
    }
}

/// A read-only handle on the accepted plan.
#[derive(Clone, Debug)]
pub struct Snapshot(Arc<Plan>);

impl Snapshot {
    pub fn plan(&self) -> &Plan {
        &self.0
    }
}

/// A scenario: the accepted base, read through a snapshot, and the scenario's own changes.
#[derive(Clone, Debug)]
pub struct Scenario {
    base: Snapshot,
    /// Receipts made later, by a declared range of calendar days.
    delays: BTreeMap<EventId, Days>,
}

impl Scenario {
    /// A new scenario over `base`, with no change.
    pub fn branch(base: Snapshot) -> Scenario {
        Scenario {
            base,
            delays: BTreeMap::new(),
        }
    }

    pub fn base(&self) -> &Snapshot {
        &self.base
    }

    pub fn delays(&self) -> &BTreeMap<EventId, Days> {
        &self.delays
    }

    /// Delays receipt `event` by `days` calendar days.
    pub fn delay(&mut self, event: EventId, days: Days) -> Result<(), String> {
        let plan = self.base.plan();
        match plan.events.get(event).map(|e| &e.what) {
            Some(What::Receipt { .. }) if days.low <= days.nominal && days.nominal <= days.high => {
                self.delays.insert(event, days);
                Ok(())
            }
            Some(_) => Err("only a receipt with an ordered range of days can be delayed".into()),
            None => Err("no such event".into()),
        }
    }

    /// Drops the scenario: its changes and nothing else. Returns how many there were.
    pub fn discard(self) -> usize {
        self.delays.len()
    }
}

/// A proposal a scenario makes: a person reviews it; nothing is ordered, reserved or sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proposal {
    pub text: String,
}

/// Where an evaluator puts what it proposes. It can only collect proposals.
#[derive(Clone, Debug, Default)]
pub struct Proposals(Vec<Proposal>);

impl Proposals {
    pub fn propose(&mut self, text: String) {
        self.0.push(Proposal { text });
    }

    pub fn all(&self) -> &[Proposal] {
        &self.0
    }
}

/// Fixture B14's delay case (13.X01, R0977): a plant's mineral feeds Line 1 at a declared yield
/// of 0.8 for 8 t of product a working day; three orders pick the product; spare parts at the
/// workshop merely relate to the line. Calendar: from Monday 7 December 2026, Monday to Friday,
/// Friday 25 December a holiday; fifteen working days ahead; prices in EUR cents.
pub fn b14() -> Plan {
    let kg = |t: i128| Q::int(t * 1_000);
    let ratio = |n, d| Q::new(n, d).unwrap_or(Q::ZERO);
    let euros = |e: i128| Q::int(e * 100);
    let receipt = |name: &str, key, day, quantity, from: &str| Event {
        name: name.to_string(),
        key,
        day,
        what: What::Receipt {
            quantity,
            from: from.to_string(),
        },
    };
    let order = |name: &str, day, quantity, to: &str, transport, due, penalty| Event {
        name: name.to_string(),
        key: PRODUCT,
        day,
        what: What::Order {
            quantity,
            to: to.to_string(),
            transport,
            due,
            penalty,
        },
    };
    let supplies = |from, to| Relation {
        from,
        to,
        meaning: Meaning::Supplies,
    };
    Plan {
        calendar: Calendar::weekdays(20_794, vec![18]),
        stocks: vec![
            Stock {
                resource: "Mineral".into(),
                location: "Plant".into(),
                unit: Unit::Kilogram,
                opening: kg(30),
                draw: Range {
                    low: Q::ZERO,
                    nominal: Q::ZERO,
                    high: kg(1),
                },
            },
            Stock {
                resource: "Product".into(),
                location: "Plant".into(),
                unit: Unit::Kilogram,
                opening: kg(5),
                draw: Range::exact(Q::ZERO),
            },
            Stock {
                resource: "Spare parts".into(),
                location: "Workshop".into(),
                unit: Unit::Piece,
                opening: Q::int(12),
                draw: Range::exact(Q::int(1)),
            },
        ],
        lines: vec![Line {
            name: "Line 1".into(),
            input: MINERAL,
            output: PRODUCT,
            output_per_day: kg(8),
            yields: Range {
                low: ratio(2, 3),
                nominal: ratio(4, 5),
                high: ratio(8, 9),
            },
            idle_cost: Some(euros(1_200)),
        }],
        events: vec![
            receipt("Shipment S0", MINERAL, 1, kg(20), "Quarry A"),
            receipt("Shipment S1", MINERAL, 2, kg(60), "Quarry A"),
            receipt("Shipment S2", MINERAL, 11, kg(50), "Quarry A"),
            order("Order O0", 2, kg(10), "Depot", Some(1), 3, Some(euros(100))),
            order(
                "Order O1",
                8,
                kg(43),
                "Harbour",
                Some(2),
                10,
                Some(euros(250)),
            ),
            order("Order O2", 11, kg(16), "Mill", None, 15, Some(euros(300))),
            receipt("Spares delivery", SPARES, 7, Q::int(10), "Supplier D"),
        ],
        relations: vec![
            supplies(Node::Event(0), Node::Stock(MINERAL)),
            supplies(Node::Event(S1), Node::Stock(MINERAL)),
            supplies(Node::Event(2), Node::Stock(MINERAL)),
            Relation {
                from: Node::Stock(MINERAL),
                to: Node::Line(0),
                meaning: Meaning::Consumes,
            },
            supplies(Node::Line(0), Node::Stock(PRODUCT)),
            supplies(Node::Stock(PRODUCT), Node::Event(3)),
            supplies(Node::Stock(PRODUCT), Node::Event(4)),
            supplies(Node::Stock(PRODUCT), Node::Event(5)),
            supplies(Node::Event(6), Node::Stock(SPARES)),
            Relation {
                from: Node::Stock(SPARES),
                to: Node::Line(0),
                meaning: Meaning::Relates,
            },
        ],
        substitutes: vec![
            Substitute {
                name: "Mineral from Supplier B".into(),
                key: MINERAL,
                qualified: true,
                quantity: None,
            },
            Substitute {
                name: "Mineral from Supplier C".into(),
                key: MINERAL,
                qualified: false,
                quantity: Some(kg(40)),
            },
        ],
        horizon: 15,
        currency: "EUR".into(),
    }
}

/// B14's stocks and the shipment its delay case moves.
pub const MINERAL: KeyId = 0;
pub const PRODUCT: KeyId = 1;
pub const SPARES: KeyId = 2;
pub const S1: EventId = 1;
/// Shipment S1's declared delay: seven calendar days, three to nine.
pub const S1_LATE: Days = Days {
    low: 3,
    nominal: 7,
    high: 9,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fixture_is_accepted_with_a_balanced_ledger() {
        let accepted = Accepted::new(b14()).unwrap();
        let ledger = accepted.inspect();
        assert_eq!((ledger.movements, ledger.postings), (3, 6));
        assert_eq!(ledger.sum, Some(0));
        assert_eq!(ledger.available, Some(35_012));
        assert_eq!(Unit::Kilogram.show(Q::int(43_000)), "43 t");
        assert_eq!(Unit::Piece.show(Q::int(17)), "17 pc");
    }

    #[test]
    fn a_scenario_delays_only_receipts_and_discarding_drops_its_changes() {
        let accepted = Accepted::new(b14()).unwrap();
        let before = accepted.inspect();
        let mut s = Scenario::branch(accepted.snapshot());
        assert!(s.delay(4, S1_LATE).is_err());
        s.delay(S1, S1_LATE).unwrap();
        assert_eq!(s.delays().len(), 1);
        assert_eq!(s.discard(), 1);
        assert_eq!(accepted.inspect(), before);
    }

    #[test]
    fn chained_lines_and_orders_off_a_line_are_refused() {
        let mut plan = b14();
        plan.events[3].key = MINERAL;
        assert!(plan.check().is_err());
        let mut plan = b14();
        let mut second = plan.lines[0].clone();
        second.input = PRODUCT;
        second.output = SPARES;
        plan.lines.push(second);
        assert!(plan.check().is_err());
    }
}
