//! The relation Castle's colour rules (RL35–RL54): rules that recolour a relation view's cards and
//! link arrows from Record data. Plain data and pure functions: the rule model as an Area saves it
//! (JSON), its checks before "Apply color rules" (RL63), what a new rule and a new condition start
//! with (RL58, RL60), and the evaluation — top to bottom, the first matching rule per colour wins
//! (RL47–RL48) — over the backend's rows as JSON, so quantities compare exactly as decimals
//! (RL40) and never through a float.
//!
//! The relation view itself (members, the graph layout, an arrow per link between two members) is
//! `lince_components::protein`'s; the store's "Relation Castle" is the Program's
//! (`records::relation_area`). The rules' editor, the run that reads their inputs and the colours
//! they give the cards and arrows are [`crate::rules`]'s.

use serde_json::{Value, json};
use std::cmp::Ordering;

/// Rules per Area, conditions per rule (RL35, RL36).
pub const RULES_MAX: usize = 128;
pub const CONDITIONS_MAX: usize = 32;
/// A name, a concept or a unit holds at most this many bytes (RL35, RL46); a number this many
/// characters (RL40).
pub const TEXT_MAX: usize = 128;
pub const NUMBER_MAX: usize = 64;

/// The editor's sentences (RL48, RL63).
pub const ORDER_NOTE: &str = "Rules run top to bottom. The first match for each color wins; unmatched colors use the underlying style.";
pub const READY: &str = "Ready to apply. Matching colors update with Record data and theme tokens.";
pub const INCOMPLETE: &str = "Some rules are incomplete or have invalid quantities or ranges.";
pub const REFUSED: &str =
    "Check quantities, range endpoints, units and color choices before applying.";

/// The theme colours a rule may name, in the dropdown's order (RL38).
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

/// A decimal number compared exactly, digit by digit (RL40: 9007199254740993.125 is told apart
/// from 9007199254740993.126).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decimal {
    negative: bool,
    whole: String,
    fraction: String,
}

impl Decimal {
    /// A number of at most [`NUMBER_MAX`] characters, spaces around it ignored: an optional sign,
    /// digits, an optional fraction.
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

/// Parsed numbers are in one form (no leading or trailing zeros, no negative zero), so equal
/// values are equal structures and the order is the numbers' own.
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

/// What a rule colours (RL35).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Target {
    #[default]
    Card,
    Link,
}

/// Whose data a condition reads: the card's Record, or an end of the link (RL39).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Side {
    #[default]
    Record,
    Source,
    Destination,
}

/// "Outgoing", "Incoming", "Either direction" (RL41).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Direction {
    Outgoing,
    Incoming,
    #[default]
    Either,
}

/// "Any unit", "Unitless only", "Specific unit" (RL45).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Unit {
    #[default]
    Any,
    Unitless,
    Exact(String),
}

/// The comparisons, in the dropdown's order (RL40).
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

/// A quantity comparison (RL40): a new one is "At least" 0, with To 10 and both ends included
/// (RL60).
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

    /// A number; for "Between", "From" below "To", or equal with both ends included (RL40).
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

    /// Whether `value` — a decimal as text — matches; anything else never does, not even "Does
    /// not equal" (RL39).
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

/// A condition of a rule (RL39–RL45).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Condition {
    /// "Record quantity".
    Quantity {
        record: Side,
        comparison: Comparison,
        unit: Unit,
    },
    /// "Record assertion or link".
    Assertion {
        record: Side,
        predicate: String,
        family: bool,
        direction: Direction,
        present: bool,
        quantity: Option<Comparison>,
        unit: Unit,
    },
    /// "This link's assertion" (link rules only).
    Link {
        predicate: String,
        family: bool,
        quantity: Option<Comparison>,
        unit: Unit,
    },
}

/// A colour a rule sets (RL37): a theme colour by its place in [`TOKENS`], or a specific one
/// (red, green, blue, opacity).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Colour {
    Token(u8),
    Specific([u8; 4]),
}

/// "Specific color" starts here (RL61).
pub const SPECIFIC_START: Colour = Colour::Specific([0x63, 0x66, 0xF1, 0xFF]);

/// The colours a rule sets, or those that won for a card or a link (RL37, RL48).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Colours {
    pub background: Option<Colour>,
    pub text: Option<Colour>,
    pub border: Option<Colour>,
    pub link: Option<Colour>,
}

impl Colours {
    /// Takes each colour `other` sets that is still unset: the first match wins (RL48).
    fn fill(&mut self, other: &Colours) {
        self.background = self.background.or(other.background);
        self.text = self.text.or(other.text);
        self.border = self.border.or(other.border);
        self.link = self.link.or(other.link);
    }
}

/// "Match all conditions" or "Match any condition" (RL35).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    All,
    Any,
}

/// A colour rule (RL35).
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

    /// No conversion: "kg" never matches "g" (RL45).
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

/// Whether `assertion` is of the concept named, with the quantity and unit asked (RL42, RL44).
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
    /// A new condition (RL60): "Record quantity", "At least" 0, of the card's Record or, in a link
    /// rule, the source Record.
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

    /// Whether it may be applied in a rule of `target` (RL39–RL46).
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
    /// A new card rule (RL58): "Card color", on, one "Record quantity" condition, background
    /// "Warning".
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

    /// A new link rule (RL58): "Link color", on, one "This link's assertion" condition for "*",
    /// colour "Accent and focus".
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

    /// Whether it may be applied (RL35, RL37): a name, at most 32 valid conditions, and at least
    /// one colour of its target.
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

/// Whether a set of rules may be applied (RL36, RL64); the status line says which (RL63).
pub fn valid(rules: &[Rule]) -> bool {
    rules.len() <= RULES_MAX && rules.iter().all(Rule::valid)
}

/// The colours the rules give a card (`link` none: the card's Record in `record`) or a link (its
/// assertion in `link`, its ends' Records in `source` and `destination`): only rules that are on
/// and aimed at the target count, top to bottom; a rule without conditions always matches; for
/// each colour the first matching rule that sets it wins (RL47–RL48).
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

/// The concept families the rules name (RL12): the texts of family conditions, trimmed, each
/// once, "*" left out; at most 128.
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

/// The rules as an Area's settings keep them (RL70): JSON text.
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

/// The rules of saved settings; `None` when they cannot be read or may not be applied (RL71: such
/// an Area's rules are left out).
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
