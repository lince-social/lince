use serde_json::{Value, json};
use std::cmp::Ordering;

pub const RULES_MAX: usize = 128;
pub const CONDITIONS_MAX: usize = 32;
pub const TEXT_MAX: usize = 128;
pub const NUMBER_MAX: usize = 64;

pub const ORDER_NOTE: &str = "Rules run top to bottom. The first match for each color wins; unmatched colors use the underlying style.";
pub const READY: &str = "Ready to apply. Matching colors update with Record data and theme tokens.";
pub const INCOMPLETE: &str = "Some rules are incomplete or have invalid quantities or ranges.";
pub const REFUSED: &str =
    "Check quantities, range endpoints, units and color choices before applying.";

pub const TOKENS: [&str; 19] = [
    "Panel background",
    "Interface text and icons",
    "Accent and focus",
    "Warning",
    "Error",
    "Canvas background",
    "Canvas grid",
    "Table grid",
    "Sand background",
    "Sand border",
    "Sand text",
    "Clock track",
    "Clock events",
    "Clock overlapping events",
    "Clock present marker",
    "Clock secondary text",
    "Edit mode connections",
    "Edit mode connection fill",
    "Controls corner color",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decimal {
    negative: bool,
    whole: String,
    fraction: String,
}

impl Decimal {
    pub fn parse(text: &str) -> Option<Decimal> {
        if text.len() > NUMBER_MAX {
            return None;
        }
        let t = text.trim();
        let (negative, rest) = match t.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, t.strip_prefix('+').unwrap_or(t)),
        };
        let (whole, fraction) = rest.split_once('.').unwrap_or((rest, ""));
        let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
        if (whole.is_empty() && fraction.is_empty()) || !digits(whole) || !digits(fraction) {
            return None;
        }
        let (whole, fraction) = (
            whole.trim_start_matches('0'),
            fraction.trim_end_matches('0'),
        );
        let zero = whole.is_empty() && fraction.is_empty();
        Some(Decimal {
            negative: negative && !zero,
            whole: whole.to_string(),
            fraction: fraction.to_string(),
        })
    }
}

impl Ord for Decimal {
    fn cmp(&self, other: &Decimal) -> Ordering {
        let size = self
            .whole
            .len()
            .cmp(&other.whole.len())
            .then_with(|| self.whole.cmp(&other.whole))
            .then_with(|| self.fraction.cmp(&other.fraction));
        match (self.negative, other.negative) {
            (false, true) => Ordering::Greater,
            (true, false) => Ordering::Less,
            (true, true) => size.reverse(),
            (false, false) => size,
        }
    }
}

impl PartialOrd for Decimal {
    fn partial_cmp(&self, other: &Decimal) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Target {
    #[default]
    Card,
    Link,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Side {
    #[default]
    Record,
    Source,
    Destination,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Direction {
    Outgoing,
    Incoming,
    #[default]
    Either,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Unit {
    #[default]
    Any,
    Unitless,
    Exact(String),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Operator {
    Equal,
    NotEqual,
    Greater,
    #[default]
    AtLeast,
    Less,
    AtMost,
    Between,
}

impl Operator {
    pub const ALL: [Operator; 7] = [
        Operator::Equal,
        Operator::NotEqual,
        Operator::Greater,
        Operator::AtLeast,
        Operator::Less,
        Operator::AtMost,
        Operator::Between,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Operator::Equal => "Equals",
            Operator::NotEqual => "Does not equal",
            Operator::Greater => "Higher than",
            Operator::AtLeast => "At least",
            Operator::Less => "Lower than",
            Operator::AtMost => "At most",
            Operator::Between => "Between",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Operator::Equal => "equal",
            Operator::NotEqual => "not_equal",
            Operator::Greater => "greater",
            Operator::AtLeast => "at_least",
            Operator::Less => "less",
            Operator::AtMost => "at_most",
            Operator::Between => "between",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Comparison {
    pub operator: Operator,
    pub value: String,
    pub upper: String,
    pub include_lower: bool,
    pub include_upper: bool,
}

impl Default for Comparison {
    fn default() -> Self {
        Comparison {
            operator: Operator::AtLeast,
            value: "0".into(),
            upper: "10".into(),
            include_lower: true,
            include_upper: true,
        }
    }
}

impl Comparison {
    fn bounds(&self) -> (Option<Decimal>, Option<Decimal>) {
        let lower = Decimal::parse(&self.value);
        let upper = if lower.is_some() && self.operator == Operator::Between {
            Decimal::parse(&self.upper)
        } else {
            None
        };
        (lower, upper)
    }

    pub fn valid(&self) -> bool {
        let (lower, upper) = self.bounds();
        lower.is_some_and(|lower| {
            self.operator != Operator::Between
                || upper.is_some_and(|upper| {
                    let order = lower.cmp(&upper);
                    order.is_lt() || (order.is_eq() && self.include_lower && self.include_upper)
                })
        })
    }

    pub fn matches(&self, value: &Value) -> bool {
        let Some(value) = value.as_str().and_then(Decimal::parse) else {
            return false;
        };
        let (Some(lower), upper) = self.bounds() else {
            return false;
        };
        let order = value.cmp(&lower);
        match self.operator {
            Operator::Equal => order.is_eq(),
            Operator::NotEqual => !order.is_eq(),
            Operator::Greater => order.is_gt(),
            Operator::AtLeast => !order.is_lt(),
            Operator::Less => order.is_lt(),
            Operator::AtMost => !order.is_gt(),
            Operator::Between => upper.is_some_and(|upper| {
                let end = value.cmp(&upper);
                (order.is_gt() || (self.include_lower && order.is_eq()))
                    && (end.is_lt() || (self.include_upper && end.is_eq()))
            }),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Condition {
    Quantity {
        record: Side,
        comparison: Comparison,
        unit: Unit,
    },
    Assertion {
        record: Side,
        predicate: String,
        family: bool,
        direction: Direction,
        present: bool,
        quantity: Option<Comparison>,
        unit: Unit,
    },
    Link {
        predicate: String,
        family: bool,
        quantity: Option<Comparison>,
        unit: Unit,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Colour {
    Token(u8),
    Specific([u8; 4]),
}

pub const SPECIFIC_START: Colour = Colour::Specific([0x63, 0x66, 0xF1, 0xFF]);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Colours {
    pub background: Option<Colour>,
    pub text: Option<Colour>,
    pub border: Option<Colour>,
    pub link: Option<Colour>,
}

impl Colours {
    fn fill(&mut self, other: &Colours) {
        self.background = self.background.or(other.background);
        self.text = self.text.or(other.text);
        self.border = self.border.or(other.border);
        self.link = self.link.or(other.link);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    All,
    Any,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    pub name: String,
    pub enabled: bool,
    pub target: Target,
    pub mode: Mode,
    pub conditions: Vec<Condition>,
    pub colours: Colours,
}

fn identifier(text: &str) -> bool {
    !text.trim().is_empty() && text.len() <= TEXT_MAX && !text.contains('\0')
}

impl Unit {
    fn valid(&self) -> bool {
        match self {
            Unit::Exact(unit) => identifier(unit),
            _ => true,
        }
    }

    fn matches(&self, entry: &Value) -> bool {
        match self {
            Unit::Any => true,
            Unit::Unitless => entry["unit"].is_null(),
            Unit::Exact(unit) => {
                let unit = Some(unit.trim());
                entry["unit"].as_str() == unit
                    || entry["unit_name"].as_str() == unit
                    || entry["relation_context"]["unit_name"].as_str() == unit
            }
        }
    }
}

fn assertion_matches(
    assertion: &Value,
    predicate: &str,
    family: bool,
    quantity: Option<&Comparison>,
    unit: &Unit,
) -> bool {
    let predicate = predicate.trim();
    let concept = predicate == "*"
        || if family {
            assertion["families"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|v| v.as_str() == Some(predicate))
        } else {
            assertion["predicate_uid"].as_str() == Some(predicate)
                || assertion["predicate"].as_str() == Some(predicate)
        };
    !assertion.is_null()
        && concept
        && quantity.is_none_or(|c| c.matches(&assertion["quantity"]))
        && unit.matches(assertion)
}

impl Condition {
    pub fn new(target: Target) -> Condition {
        Condition::Quantity {
            record: if target == Target::Card {
                Side::Record
            } else {
                Side::Source
            },
            comparison: Comparison::default(),
            unit: Unit::Any,
        }
    }

    pub fn valid(&self, target: Target) -> bool {
        let side = |s: Side| (target == Target::Card) == (s == Side::Record);
        match self {
            Condition::Quantity {
                record,
                comparison,
                unit,
            } => side(*record) && comparison.valid() && unit.valid(),
            Condition::Assertion {
                record,
                predicate,
                quantity,
                unit,
                ..
            } => {
                side(*record)
                    && identifier(predicate)
                    && quantity.as_ref().is_none_or(Comparison::valid)
                    && unit.valid()
            }
            Condition::Link {
                predicate,
                quantity,
                unit,
                ..
            } => {
                target == Target::Link
                    && identifier(predicate)
                    && quantity.as_ref().is_none_or(Comparison::valid)
                    && unit.valid()
            }
        }
    }

    fn matches<'v>(&self, row: &impl Fn(Side) -> &'v Value, link: &Value) -> bool {
        match self {
            Condition::Quantity {
                record,
                comparison,
                unit,
            } => comparison.matches(&row(*record)["quantity"]) && unit.matches(row(*record)),
            Condition::Assertion {
                record,
                predicate,
                family,
                direction,
                present,
                quantity,
                unit,
            } => {
                let record = row(*record);
                let uid = record["uid"].as_str();
                let assertions = &record["relation_context"]["assertions"];
                let found = assertions.as_array().into_iter().flatten().any(|a| {
                    let (from, to) = (a["from"].as_str() == uid, a["to"].as_str() == uid);
                    let incident = uid.is_some()
                        && match direction {
                            Direction::Outgoing => from,
                            Direction::Incoming => to,
                            Direction::Either => from || to,
                        };
                    incident && assertion_matches(a, predicate, *family, quantity.as_ref(), unit)
                });
                assertions.is_array() && found == *present
            }
            Condition::Link {
                predicate,
                family,
                quantity,
                unit,
            } => assertion_matches(link, predicate, *family, quantity.as_ref(), unit),
        }
    }
}

impl Rule {
    pub fn card() -> Rule {
        Rule {
            name: "Card color".into(),
            enabled: true,
            target: Target::Card,
            mode: Mode::All,
            conditions: vec![Condition::new(Target::Card)],
            colours: Colours {
                background: Some(Colour::Token(3)),
                ..Colours::default()
            },
        }
    }

    pub fn link() -> Rule {
        let any = Condition::Link {
            predicate: "*".into(),
            family: false,
            quantity: None,
            unit: Unit::Any,
        };
        Rule {
            name: "Link color".into(),
            enabled: true,
            target: Target::Link,
            mode: Mode::All,
            conditions: vec![any],
            colours: Colours {
                link: Some(Colour::Token(2)),
                ..Colours::default()
            },
        }
    }

    pub fn valid(&self) -> bool {
        let coloured = match self.target {
            Target::Card => {
                self.colours.background.is_some()
                    || self.colours.text.is_some()
                    || self.colours.border.is_some()
            }
            Target::Link => self.colours.link.is_some(),
        };
        let tokens = [
            self.colours.background,
            self.colours.text,
            self.colours.border,
            self.colours.link,
        ]
        .iter()
        .flatten()
        .all(|c| !matches!(c, Colour::Token(t) if *t as usize >= TOKENS.len()));
        self.name.len() <= TEXT_MAX
            && !self.name.contains('\0')
            && self.conditions.len() <= CONDITIONS_MAX
            && self.conditions.iter().all(|c| c.valid(self.target))
            && coloured
            && tokens
    }
}

pub fn valid(rules: &[Rule]) -> bool {
    rules.len() <= RULES_MAX && rules.iter().all(Rule::valid)
}

pub fn evaluate(
    rules: &[Rule],
    target: Target,
    record: &Value,
    source: &Value,
    destination: &Value,
    link: &Value,
) -> Colours {
    let mut colours = Colours::default();
    let row = |side: Side| match side {
        Side::Record => record,
        Side::Source => source,
        Side::Destination => destination,
    };
    for rule in rules.iter().filter(|r| r.enabled && r.target == target) {
        let matched = rule.conditions.is_empty()
            || match rule.mode {
                Mode::All => rule.conditions.iter().all(|c| c.matches(&row, link)),
                Mode::Any => rule.conditions.iter().any(|c| c.matches(&row, link)),
            };
        if matched {
            colours.fill(&rule.colours);
        }
    }
    colours
}

pub fn families(rules: &[Rule]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for c in rules.iter().flat_map(|r| r.conditions.iter()) {
        let (Condition::Assertion {
            predicate,
            family: true,
            ..
        }
        | Condition::Link {
            predicate,
            family: true,
            ..
        }) = c
        else {
            continue;
        };
        let name = predicate.trim();
        if name != "*" && !name.is_empty() && !out.iter().any(|f| f == name) && out.len() < 128 {
            out.push(name.to_string());
        }
    }
    out
}

fn colour_json(c: &Option<Colour>) -> Value {
    match c {
        None => Value::Null,
        Some(Colour::Token(t)) => json!({ "token": t }),
        Some(Colour::Specific(rgba)) => json!({ "rgba": rgba }),
    }
}

fn colour_of(v: &Value) -> Option<Colour> {
    if let Some(t) = v.get("token").and_then(Value::as_u64) {
        return Some(Colour::Token(u8::try_from(t).ok()?));
    }
    let rgba = v.get("rgba")?.as_array()?;
    let part = |i: usize| {
        rgba.get(i)
            .and_then(Value::as_u64)
            .and_then(|x| u8::try_from(x).ok())
    };
    Some(Colour::Specific([part(0)?, part(1)?, part(2)?, part(3)?]))
}

fn unit_json(u: &Unit) -> Value {
    match u {
        Unit::Any => json!("any"),
        Unit::Unitless => json!("unitless"),
        Unit::Exact(name) => json!({ "exact": name }),
    }
}

fn unit_of(v: &Value) -> Unit {
    match (v.as_str(), v.get("exact").and_then(Value::as_str)) {
        (_, Some(name)) => Unit::Exact(name.to_string()),
        (Some("unitless"), _) => Unit::Unitless,
        _ => Unit::Any,
    }
}

fn comparison_json(c: &Comparison) -> Value {
    json!({ "operator": c.operator.key(), "value": c.value, "upper": c.upper, "include_lower": c.include_lower, "include_upper": c.include_upper })
}

fn comparison_of(v: &Value) -> Option<Comparison> {
    let operator = Operator::ALL
        .into_iter()
        .find(|o| Some(o.key()) == v["operator"].as_str())?;
    Some(Comparison {
        operator,
        value: v["value"].as_str()?.to_string(),
        upper: v["upper"].as_str().unwrap_or("10").to_string(),
        include_lower: v["include_lower"].as_bool().unwrap_or(true),
        include_upper: v["include_upper"].as_bool().unwrap_or(true),
    })
}

fn side_key(s: Side) -> &'static str {
    match s {
        Side::Record => "record",
        Side::Source => "source",
        Side::Destination => "destination",
    }
}

fn side_of(v: &Value) -> Side {
    match v.as_str() {
        Some("source") => Side::Source,
        Some("destination") => Side::Destination,
        _ => Side::Record,
    }
}

fn condition_json(c: &Condition) -> Value {
    match c {
        Condition::Quantity {
            record,
            comparison,
            unit,
        } => {
            json!({ "quantity": { "record": side_key(*record), "comparison": comparison_json(comparison), "unit": unit_json(unit) } })
        }
        Condition::Assertion {
            record,
            predicate,
            family,
            direction,
            present,
            quantity,
            unit,
        } => {
            let direction = match direction {
                Direction::Outgoing => "outgoing",
                Direction::Incoming => "incoming",
                Direction::Either => "either",
            };
            json!({ "assertion": { "record": side_key(*record), "predicate": predicate, "family": family, "direction": direction, "present": present, "quantity": quantity.as_ref().map(comparison_json), "unit": unit_json(unit) } })
        }
        Condition::Link {
            predicate,
            family,
            quantity,
            unit,
        } => {
            json!({ "link": { "predicate": predicate, "family": family, "quantity": quantity.as_ref().map(comparison_json), "unit": unit_json(unit) } })
        }
    }
}

fn condition_of(v: &Value) -> Option<Condition> {
    let (key, c) = v.as_object()?.iter().next()?;
    let quantity = || {
        if c["quantity"].is_null() {
            Some(None)
        } else {
            comparison_of(&c["quantity"]).map(Some)
        }
    };
    let predicate = || c["predicate"].as_str().map(str::to_string);
    let family = c["family"].as_bool().unwrap_or(false);
    Some(match key.as_str() {
        "quantity" => Condition::Quantity {
            record: side_of(&c["record"]),
            comparison: comparison_of(&c["comparison"])?,
            unit: unit_of(&c["unit"]),
        },
        "assertion" => {
            let direction = match c["direction"].as_str() {
                Some("outgoing") => Direction::Outgoing,
                Some("incoming") => Direction::Incoming,
                _ => Direction::Either,
            };
            Condition::Assertion {
                record: side_of(&c["record"]),
                predicate: predicate()?,
                family,
                direction,
                present: c["present"].as_bool().unwrap_or(true),
                quantity: quantity()?,
                unit: unit_of(&c["unit"]),
            }
        }
        "link" => Condition::Link {
            predicate: predicate()?,
            family,
            quantity: quantity()?,
            unit: unit_of(&c["unit"]),
        },
        _ => return None,
    })
}

pub fn to_json(rules: &[Rule]) -> String {
    let rules: Vec<Value> = rules
        .iter()
        .map(|r| {
            json!({
                "name": r.name, "enabled": r.enabled, "target": if r.target == Target::Card { "card" } else { "link" }, "mode": if r.mode == Mode::All { "all" } else { "any" },
                "conditions": r.conditions.iter().map(condition_json).collect::<Vec<_>>(),
                "colours": { "background": colour_json(&r.colours.background), "text": colour_json(&r.colours.text), "border": colour_json(&r.colours.border), "link": colour_json(&r.colours.link) },
            })
        })
        .collect();
    Value::Array(rules).to_string()
}

pub fn from_json(text: &str) -> Option<Vec<Rule>> {
    let v: Value = serde_json::from_str(text).ok()?;
    let mut rules = Vec::new();
    for r in v.as_array()? {
        let conditions = r["conditions"]
            .as_array()?
            .iter()
            .map(condition_of)
            .collect::<Option<Vec<_>>>()?;
        let c = &r["colours"];
        rules.push(Rule {
            name: r["name"].as_str()?.to_string(),
            enabled: r["enabled"].as_bool().unwrap_or(true),
            target: if r["target"] == "link" {
                Target::Link
            } else {
                Target::Card
            },
            mode: if r["mode"] == "any" {
                Mode::Any
            } else {
                Mode::All
            },
            conditions,
            colours: Colours {
                background: colour_of(&c["background"]),
                text: colour_of(&c["text"]),
                border: colour_of(&c["border"]),
                link: colour_of(&c["link"]),
            },
        });
    }
    valid(&rules).then_some(rules)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at_least(n: &str) -> Comparison {
        Comparison {
            value: n.into(),
            ..Comparison::default()
        }
    }

    #[test]
    fn quantities_compare_exactly_as_decimals() {
        let big = Comparison {
            operator: Operator::Equal,
            value: "9007199254740993.125".into(),
            ..Comparison::default()
        };
        assert!(
            big.matches(&json!("9007199254740993.125"))
                && !big.matches(&json!("9007199254740993.126"))
        );
        assert!(
            at_least("0").matches(&json!("0.0"))
                && at_least(" 2 ").matches(&json!("2.50"))
                && !at_least("3").matches(&json!("2.999"))
        );
        assert!(at_least("-1").matches(&json!("-0.5")) && !at_least("-1").matches(&json!("-1.5")));
        let not = Comparison {
            operator: Operator::NotEqual,
            value: "1".into(),
            ..Comparison::default()
        };
        assert!(not.matches(&json!("2")) && !not.matches(&json!("1.0")));
        assert!(
            !not.matches(&Value::Null) && !not.matches(&json!("many")) && !not.matches(&json!(2)),
            "no decimal never matches, not even Does not equal"
        );
        let between = |lo: bool, hi: bool| Comparison {
            operator: Operator::Between,
            value: "1".into(),
            upper: "2".into(),
            include_lower: lo,
            include_upper: hi,
        };
        assert!(
            between(true, true).matches(&json!("1"))
                && between(true, true).matches(&json!("2"))
                && !between(false, false).matches(&json!("1"))
                && !between(false, false).matches(&json!("2"))
                && between(false, false).matches(&json!("1.5"))
        );
        let point = |lo: bool, hi: bool| Comparison {
            operator: Operator::Between,
            value: "2".into(),
            upper: "2.0".into(),
            include_lower: lo,
            include_upper: hi,
        };
        assert!(point(true, true).valid() && !point(true, false).valid());
        assert!(
            !Comparison {
                operator: Operator::Between,
                value: "3".into(),
                upper: "2".into(),
                ..Comparison::default()
            }
            .valid()
        );
        assert!(
            !at_least("").valid() && !at_least(&"1".repeat(65)).valid() && at_least("+.5").valid()
        );
        assert_eq!(
            Decimal::parse("-0.0").map(|d| d.cmp(&Decimal::parse("0").expect("zero"))),
            Some(Ordering::Equal)
        );
    }

    #[test]
    fn the_first_matching_rule_wins_each_colour() {
        let warm = Rule {
            conditions: vec![Condition::Quantity {
                record: Side::Record,
                comparison: at_least("5"),
                unit: Unit::Any,
            }],
            ..Rule::card()
        };
        let always = Rule {
            conditions: Vec::new(),
            colours: Colours {
                background: Some(Colour::Token(4)),
                text: Some(Colour::Specific([1, 2, 3, 255])),
                ..Colours::default()
            },
            ..Rule::card()
        };
        let off = Rule {
            enabled: false,
            colours: Colours {
                border: Some(Colour::Token(0)),
                ..Colours::default()
            },
            conditions: Vec::new(),
            ..Rule::card()
        };
        let rules = [warm, always, off, Rule::link()];
        let card = |q: &str| {
            evaluate(
                &rules,
                Target::Card,
                &json!({"uid": "r_a", "quantity": q}),
                &Value::Null,
                &Value::Null,
                &Value::Null,
            )
        };
        assert_eq!(
            card("7"),
            Colours {
                background: Some(Colour::Token(3)),
                text: Some(Colour::Specific([1, 2, 3, 255])),
                border: None,
                link: None
            }
        );
        assert_eq!(
            card("1").background,
            Some(Colour::Token(4)),
            "the rule below sets what the first did not match"
        );
        let link = evaluate(
            &rules,
            Target::Link,
            &Value::Null,
            &json!({}),
            &json!({}),
            &json!({"predicate": "blocks"}),
        );
        assert_eq!(
            link,
            Colours {
                link: Some(Colour::Token(2)),
                ..Colours::default()
            },
            "a link rule for * matches any link"
        );
        assert!(valid(&rules));
    }

    #[test]
    fn assertions_match_by_direction_concept_family_and_unit() {
        let record = json!({"uid": "r_a", "quantity": "1", "relation_context": {"assertions": [
            {"from": "r_a", "to": "r_b", "predicate": "needs", "predicate_uid": "c_needs", "families": ["depends"], "quantity": "2", "unit": "c_kg", "unit_name": "kg"},
            {"from": "r_c", "to": "r_a", "predicate": "blocks", "predicate_uid": "c_blocks", "families": []},
        ]}});
        let has =
            |predicate: &str, family: bool, direction: Direction, present: bool, unit: Unit| {
                let rule = Rule {
                    conditions: vec![Condition::Assertion {
                        record: Side::Record,
                        predicate: predicate.into(),
                        family,
                        direction,
                        present,
                        quantity: None,
                        unit,
                    }],
                    ..Rule::card()
                };
                evaluate(
                    &[rule],
                    Target::Card,
                    &record,
                    &Value::Null,
                    &Value::Null,
                    &Value::Null,
                )
                .background
                .is_some()
            };
        assert!(
            has("needs", false, Direction::Outgoing, true, Unit::Any)
                && has("c_needs", false, Direction::Either, true, Unit::Any)
        );
        assert!(
            !has("needs", false, Direction::Incoming, true, Unit::Any)
                && has("needs", false, Direction::Incoming, false, Unit::Any)
        );
        assert!(
            has("depends", true, Direction::Outgoing, true, Unit::Any)
                && !has("depends", false, Direction::Outgoing, true, Unit::Any)
        );
        assert!(
            has("*", false, Direction::Incoming, true, Unit::Unitless)
                && !has("needs", false, Direction::Outgoing, true, Unit::Unitless)
        );
        assert!(
            has(
                "needs",
                false,
                Direction::Outgoing,
                true,
                Unit::Exact("kg".into())
            ) && !has(
                "needs",
                false,
                Direction::Outgoing,
                true,
                Unit::Exact("g".into())
            )
        );
        let bare = json!({"uid": "r_a"});
        for present in [true, false] {
            let rule = Rule {
                conditions: vec![Condition::Assertion {
                    record: Side::Record,
                    predicate: "*".into(),
                    family: false,
                    direction: Direction::Either,
                    present,
                    quantity: None,
                    unit: Unit::Any,
                }],
                ..Rule::card()
            };
            assert!(
                evaluate(
                    &[rule],
                    Target::Card,
                    &bare,
                    &Value::Null,
                    &Value::Null,
                    &Value::Null
                )
                .background
                .is_none()
            );
        }
        let named = Rule {
            conditions: vec![Condition::Assertion {
                record: Side::Record,
                predicate: " depends ".into(),
                family: true,
                direction: Direction::Either,
                present: true,
                quantity: None,
                unit: Unit::Any,
            }],
            ..Rule::card()
        };
        assert_eq!(
            families(&[named, Rule::link()]),
            ["depends"],
            "RL12: trimmed, once, * left out"
        );
    }

    #[test]
    fn rules_are_checked_and_saved_whole() {
        let rules = vec![
            Rule::card(),
            Rule::link(),
            Rule {
                mode: Mode::Any,
                conditions: vec![Condition::Assertion {
                    record: Side::Record,
                    predicate: "needs".into(),
                    family: true,
                    direction: Direction::Outgoing,
                    present: false,
                    quantity: Some(at_least("2")),
                    unit: Unit::Exact("kg".into()),
                }],
                colours: Colours {
                    text: Some(SPECIFIC_START),
                    ..Colours::default()
                },
                ..Rule::card()
            },
        ];
        assert_eq!(from_json(&to_json(&rules)), Some(rules.clone()));
        assert!(
            !Rule {
                colours: Colours::default(),
                ..Rule::card()
            }
            .valid(),
            "a rule must set a colour"
        );
        assert!(
            !Rule {
                colours: Colours {
                    link: Some(Colour::Token(2)),
                    ..Colours::default()
                },
                ..Rule::card()
            }
            .valid(),
            "a card rule sets a card colour"
        );
        assert!(
            !Rule {
                conditions: vec![Condition::new(Target::Link)],
                ..Rule::card()
            }
            .valid(),
            "a card rule reads the card's Record"
        );
        assert!(
            !Rule {
                conditions: vec![Condition::Link {
                    predicate: " ".into(),
                    family: false,
                    quantity: None,
                    unit: Unit::Any
                }],
                ..Rule::link()
            }
            .valid(),
            "a concept must not be blank"
        );
        assert!(
            !Rule {
                conditions: vec![Condition::new(Target::Card); CONDITIONS_MAX + 1],
                ..Rule::card()
            }
            .valid()
        );
        assert!(
            !valid(&vec![Rule::card(); RULES_MAX + 1]) && valid(&vec![Rule::card(); RULES_MAX])
        );
        assert_eq!(
            from_json(r#"[{"name":"x","conditions":[],"colours":{}}]"#),
            None,
            "saved rules that may not be applied are left out"
        );
        assert_eq!(
            (TOKENS[2], TOKENS[3], Operator::ALL.map(Operator::label)[3]),
            ("Accent and focus", "Warning", "At least")
        );
    }
}
