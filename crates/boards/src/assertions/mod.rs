//! Assertions: the assertion view ([`view`], "Assertion Castle", A1–A45) and the assertion editor
//! ([`editor`], E1–E48), with the entry syntax ([`syntax`]).
//!
//! **Data.** The editor shows one Record's assertions as the rows of a live query
//! ([`rows_query`]), one row per assertion with the names already resolved ([`ROW_FIELDS`]);
//! completions come from a query of at most 12 rows re-issued as the word changes
//! ([`completion_query`]). The view reads each listed Record's `assertions` field, which today's
//! backend sends as a JSON array in a text cell ([`parse_list`], interim until assertion rows,
//! DECISIONS B-15). Writes are backend actions through the outbox ([`crate::outbox`]).

mod drag;
pub mod editor;
pub mod syntax;
pub mod view;

use std::cmp::Ordering;
use std::sync::Arc;

/// The fields of an assertion row (the editor's query).
pub const ROW_FIELDS: [&str; 7] = [
    "predicate",
    "predicate_id",
    "target",
    "address",
    "amount",
    "unit_name",
    "role",
];
/// The fields of a completion row: a concept's name, original name and id; a Record's slug and
/// head.
pub const COMPLETION_FIELDS: [&str; 5] = ["name", "original_name", "concept_id", "slug", "head"];
/// Completions per word (E26).
pub const COMPLETIONS: u32 = 12;

use crate::queries::BoardQuery;
pub use crate::queries::Complete;

/// The live query of one Record's active assertions, one row per assertion, ordered by concept
/// name, then target, then id (E12).
pub fn rows_query(record: lince_content::bus::RecordId) -> Arc<str> {
    BoardQuery::Assertions { record }.to_query()
}

/// The query of the completions for `text` (E25, E26): at most 12 rows, exact matches first,
/// then prefix matches, then alphabetical; `text` empty lists everything.
pub fn completion_query(kind: Complete, text: &str) -> Arc<str> {
    BoardQuery::Complete {
        kind,
        text: text.into(),
    }
    .to_query()
}

/// One assertion of a Record as the `assertions` field carries it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Assertion {
    pub id: String,
    /// "ordinary", "identity", …
    pub role: String,
    /// The concept's display name.
    pub predicate: String,
    pub predicate_id: String,
    /// The target Record's id, when it targets one.
    pub object: Option<String>,
    pub uri: Option<String>,
    /// The exact decimal.
    pub quantity: Option<String>,
    pub unit: Option<String>,
}

impl Assertion {
    /// No target, no unit, not the identity: the kind a list can be numbered by (A12).
    pub fn numberable(&self) -> bool {
        self.object.is_none()
            && self.uri.is_none()
            && self.unit.is_none()
            && self.role != "identity"
    }
}

/// Compares two exact decimals ("3" = "3.0"; every digit counts).
pub fn cmp_decimal(a: &str, b: &str) -> Ordering {
    fn split(s: &str) -> (bool, &str, &str) {
        let (neg, s) = match s.strip_prefix('-') {
            Some(r) => (true, r),
            None => (false, s),
        };
        let (i, f) = s.split_once('.').unwrap_or((s, ""));
        (neg, i.trim_start_matches('0'), f.trim_end_matches('0'))
    }
    let (na, ia, fa) = split(a);
    let (nb, ib, fb) = split(b);
    let zero = |i: &str, f: &str| i.is_empty() && f.is_empty();
    let (na, nb) = (na && !zero(ia, fa), nb && !zero(ib, fb));
    let mag = ia
        .len()
        .cmp(&ib.len())
        .then_with(|| ia.cmp(ib))
        .then_with(|| fa.cmp(fb));
    match (na, nb) {
        (false, false) => mag,
        (true, true) => mag.reverse(),
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
    }
}

/// A JSON value, as far as an assertion array needs one.
#[derive(Clone, Debug, PartialEq)]
enum J {
    Null,
    Text(String),
    Other(String),
}

struct Json<'a> {
    b: &'a [u8],
    i: usize,
}

impl Json<'_> {
    fn ws(&mut self) {
        while self.b.get(self.i).is_some_and(|c| c.is_ascii_whitespace()) {
            self.i += 1;
        }
    }

    fn eat(&mut self, c: u8) -> Option<()> {
        self.ws();
        (self.b.get(self.i) == Some(&c)).then(|| self.i += 1)
    }

    fn string(&mut self) -> Option<String> {
        self.eat(b'"')?;
        let mut out = Vec::new();
        loop {
            let c = *self.b.get(self.i)?;
            self.i += 1;
            match c {
                b'"' => return String::from_utf8(out).ok(),
                b'\\' => {
                    let e = *self.b.get(self.i)?;
                    self.i += 1;
                    match e {
                        b'n' => out.push(b'\n'),
                        b't' => out.push(b'\t'),
                        b'r' => out.push(b'\r'),
                        b'b' => out.push(8),
                        b'f' => out.push(12),
                        b'u' => {
                            let h = std::str::from_utf8(self.b.get(self.i..self.i + 4)?).ok()?;
                            self.i += 4;
                            let mut cp = u32::from_str_radix(h, 16).ok()?;
                            if (0xD800..0xDC00).contains(&cp)
                                && self.b.get(self.i..self.i + 2) == Some(b"\\u")
                            {
                                let l = u32::from_str_radix(
                                    std::str::from_utf8(self.b.get(self.i + 2..self.i + 6)?)
                                        .ok()?,
                                    16,
                                )
                                .ok()?;
                                self.i += 6;
                                cp = 0x10000 + ((cp - 0xD800) << 10) + (l - 0xDC00);
                            }
                            let mut buf = [0u8; 4];
                            out.extend_from_slice(
                                char::from_u32(cp)?.encode_utf8(&mut buf).as_bytes(),
                            );
                        }
                        other => out.push(other),
                    }
                }
                other => out.push(other),
            }
        }
    }

    /// Any value; nested objects and arrays are skipped and kept as `Other`.
    fn value(&mut self) -> Option<J> {
        self.ws();
        match *self.b.get(self.i)? {
            b'"' => self.string().map(J::Text),
            b'{' | b'[' => {
                let start = self.i;
                let mut depth = 0i32;
                while let Some(&c) = self.b.get(self.i) {
                    match c {
                        b'"' => {
                            self.string()?;
                            continue;
                        }
                        b'{' | b'[' => depth += 1,
                        b'}' | b']' => {
                            depth -= 1;
                            if depth == 0 {
                                self.i += 1;
                                break;
                            }
                        }
                        _ => {}
                    }
                    self.i += 1;
                }
                Some(J::Other(
                    String::from_utf8_lossy(&self.b[start..self.i]).into_owned(),
                ))
            }
            _ => {
                let start = self.i;
                while self
                    .b
                    .get(self.i)
                    .is_some_and(|c| !matches!(c, b',' | b'}' | b']') && !c.is_ascii_whitespace())
                {
                    self.i += 1;
                }
                let t = String::from_utf8_lossy(&self.b[start..self.i]).into_owned();
                Some(if t == "null" { J::Null } else { J::Other(t) })
            }
        }
    }
}

/// The assertions of a Record's `assertions` field: a JSON array of objects with `uid`, `role`,
/// `predicate`, `predicate_uid`, `object`, `uri`, `quantity` (an exact decimal as text) and
/// `unit`. `None` when the text is not such an array.
pub fn parse_list(text: &str) -> Option<Vec<Assertion>> {
    let mut p = Json {
        b: text.as_bytes(),
        i: 0,
    };
    p.eat(b'[')?;
    let mut out = Vec::new();
    if p.eat(b']').is_some() {
        return Some(out);
    }
    loop {
        p.eat(b'{')?;
        let mut a = Assertion::default();
        if p.eat(b'}').is_none() {
            loop {
                let k = p.string()?;
                p.eat(b':')?;
                let v = p.value()?;
                let text = |v: J| match v {
                    J::Text(s) => Some(s),
                    J::Other(s) if !s.starts_with(['{', '[']) => Some(s),
                    _ => None,
                };
                match k.as_str() {
                    "uid" => a.id = text(v).unwrap_or_default(),
                    "role" => a.role = text(v).unwrap_or_default(),
                    "predicate" => a.predicate = text(v).unwrap_or_default(),
                    "predicate_uid" => a.predicate_id = text(v).unwrap_or_default(),
                    "object" => a.object = text(v),
                    "uri" => a.uri = text(v),
                    "quantity" => a.quantity = text(v),
                    "unit" => a.unit = text(v),
                    _ => {}
                }
                if p.eat(b',').is_none() {
                    p.eat(b'}')?;
                    break;
                }
            }
        }
        out.push(a);
        if p.eat(b',').is_none() {
            p.eat(b']')?;
            return Some(out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimals_compare_exactly() {
        assert_eq!(cmp_decimal("3", "3.0"), Ordering::Equal);
        assert_eq!(
            cmp_decimal("9007199254740992", "9007199254740993"),
            Ordering::Less
        );
        assert_eq!(cmp_decimal("-2.5", "-2.25"), Ordering::Less);
        assert_eq!(cmp_decimal("-0", "0"), Ordering::Equal);
        assert_eq!(cmp_decimal("10", "9.99"), Ordering::Greater);
        assert_eq!(cmp_decimal("0.10", "0.1"), Ordering::Equal);
    }

    #[test]
    fn the_assertions_field_reads_as_assertions() {
        let t = r#"[{"uid":"a_1","role":"ordinary","predicate":"cost","predicate_uid":"c_7","object":null,"uri":null,"resolved_object":null,"quantity":"9007199254740993.125","unit":null},
                   {"uid":"a_2","role":"identity","predicate":"tópos","predicate_uid":"c_8","object":"r_x","uri":null,"quantity":null,"unit":"c_9","extra":{"a":[1,2]}}]"#;
        let v = parse_list(t).unwrap();
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].quantity.as_deref(), Some("9007199254740993.125"));
        assert!(v[0].numberable());
        assert_eq!(v[1].predicate, "tópos");
        assert_eq!(v[1].object.as_deref(), Some("r_x"));
        assert!(!v[1].numberable());
        assert_eq!(parse_list("[]"), Some(vec![]));
        assert_eq!(parse_list("not json"), None);
    }
}
