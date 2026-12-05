//! Single-block CIF 1.1 token spans. Unknown items remain in the original blob.
use crate::{MAX_BYTES, Result, Span};
use std::collections::BTreeMap;
#[derive(Clone, Copy)]
struct Token {
    value: Span,
    quoted: bool,
}
impl Token {
    fn control(self, s: &str) -> bool {
        if self.quoted {
            return false;
        }
        let t = self.value.text(s);
        t.starts_with('_')
            || ["data_", "save_", "loop_", "stop_", "global_"]
                .iter()
                .any(|p| t.get(..p.len()).is_some_and(|v| v.eq_ignore_ascii_case(p)))
    }
}
struct Lexer<'a> {
    s: &'a str,
    i: usize,
}
impl Lexer<'_> {
    fn next(&mut self) -> Result<Option<Token>> {
        let bytes = self.s.as_bytes();
        let n = bytes.len();
        loop {
            while self.i < n && bytes[self.i].is_ascii_whitespace() {
                self.i += 1
            }
            if self.i == n {
                return Ok(None);
            }
            if bytes[self.i] != b'#' {
                break;
            }
            while self.i < n && bytes[self.i] != b'\n' {
                self.i += 1
            }
        }
        let start = self.i;
        let quote = bytes[start];
        self.i += 1;
        if matches!(quote, b'\'' | b'"') {
            while self.i < n {
                let j = self.i;
                self.i += 1;
                if bytes[j] == b'\n' {
                    return Err("newline in CIF quoted token".into());
                }
                if bytes[j] == quote && (self.i == n || bytes[self.i].is_ascii_whitespace()) {
                    return Ok(Some(Token {
                        value: Span::new(start + 1, j),
                        quoted: true,
                    }));
                }
            }
            return Err("unterminated CIF quote".into());
        }
        if quote == b';' && (start == 0 || bytes[start - 1] == b'\n') {
            while self.i < n {
                let j = self.i;
                self.i += 1;
                if bytes[j] == b';' && bytes[j - 1] == b'\n' {
                    return Ok(Some(Token {
                        value: Span::new(start + 1, j),
                        quoted: true,
                    }));
                }
            }
            return Err("unterminated CIF text".into());
        }
        while self.i < n && !bytes[self.i].is_ascii_whitespace() {
            self.i += 1
        }
        Ok(Some(Token {
            value: Span::new(start, self.i),
            quoted: false,
        }))
    }
}
pub(crate) struct Column {
    pub(crate) group: usize,
    pub(crate) spans: Vec<Span>,
}
pub(crate) struct Cif<'a> {
    pub(crate) s: &'a str,
    cols: BTreeMap<String, Column>,
}
impl<'a> Cif<'a> {
    pub(crate) fn parse(s: &'a str) -> Result<Self> {
        if s.len() > MAX_BYTES {
            return Err("CIF too large".into());
        }
        let mut lex = Lexer { s, i: 0 };
        let first = lex.next()?.ok_or("empty CIF")?;
        if first.quoted
            || !first
                .value
                .text(s)
                .get(..5)
                .is_some_and(|v| v.eq_ignore_ascii_case("data_"))
        {
            return Err("expected CIF data block".into());
        }
        let mut cols = BTreeMap::new();
        let mut next = lex.next()?;
        let mut group = 0;
        let mut cells = 0usize;
        while let Some(t) = next.take() {
            if cols.len() > 8192 {
                return Err("CIF tag limit".into());
            }
            group += 1;
            let name = t.value.text(s).to_ascii_lowercase();
            if t.quoted {
                return Err("unexpected CIF value".into());
            }
            if name.starts_with('_') {
                let value = lex
                    .next()?
                    .filter(|v| !v.control(s))
                    .ok_or("missing CIF scalar")?;
                if cols
                    .insert(
                        name,
                        Column {
                            group: 0,
                            spans: vec![value.value],
                        },
                    )
                    .is_some()
                {
                    return Err("duplicate CIF tag".into());
                }
                next = lex.next()?;
                cells += 1;
            } else if name == "loop_" {
                let mut names = Vec::new();
                next = lex.next()?;
                while let Some(t) = next {
                    let key = t.value.text(s);
                    if t.quoted || !key.starts_with('_') {
                        break;
                    }
                    let key = key.to_ascii_lowercase();
                    if cols.contains_key(&key) || names.contains(&key) {
                        return Err("duplicate CIF tag".into());
                    }
                    names.push(key);
                    if names.len() > 512 {
                        return Err("too many loop columns".into());
                    }
                    next = lex.next()?;
                }
                if names.is_empty() {
                    return Err("loop with no headers".into());
                }
                let mut data = vec![Vec::new(); names.len()];
                let mut n = 0;
                while let Some(v) = next {
                    if v.control(s) {
                        break;
                    }
                    data[n % names.len()].push(v.value);
                    n += 1;
                    cells += 1;
                    if cells > 32_000_000 {
                        return Err("CIF token limit".into());
                    }
                    next = lex.next()?;
                }
                if n == 0 || n % names.len() != 0 {
                    return Err("incomplete CIF loop".into());
                }
                for (key, spans) in names.into_iter().zip(data) {
                    cols.insert(key, Column { group, spans });
                }
            } else {
                return Err(format!("unsupported CIF syntax {name}"));
            }
        }
        Ok(Self { s, cols })
    }
    pub(crate) fn col(&self, key: &str) -> Result<&Column> {
        self.cols.get(key).ok_or_else(|| format!("missing {key}"))
    }
    pub(crate) fn optional(&self, key: &str) -> Option<&Column> {
        self.cols.get(key)
    }
    pub(crate) fn field(&self, key: &str, row: usize, group: usize) -> Result<Span> {
        let c = self.col(key)?;
        if c.group != group {
            return Err(format!("{key} belongs to another loop"));
        }
        c.spans
            .get(row)
            .copied()
            .ok_or_else(|| format!("missing {key} row"))
    }
    pub(crate) fn text(&self, key: &str, row: usize, group: usize) -> Result<&'a str> {
        Ok(self.field(key, row, group)?.text(self.s))
    }
    pub(crate) fn scalar(&self, key: &str) -> Result<Span> {
        self.field(key, 0, 0)
    }
}
/// Numeric literal and quoted standard uncertainty in the same units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Number {
    pub value: f64,
    pub uncertainty: Option<f64>,
}
impl Number {
    pub fn parse(s: &str) -> Result<Self> {
        let (mant, exp) = s.split_once(['E', 'e']).unwrap_or((s, "0"));
        let e: i32 = exp.parse().map_err(|_| "invalid exponent")?;
        let (m, digits) = match mant.split_once('(') {
            Some((m, u)) => (m, Some(u.strip_suffix(')').ok_or("bad uncertainty")?)),
            None => (mant, None),
        };
        let value = format!("{m}e{e}")
            .parse::<f64>()
            .map_err(|_| "bad CIF number")?;
        let decimals = m.split_once('.').map_or(0, |(_, d)| d.len() as i32);
        let uncertainty = digits
            .map(|d| -> Result<f64> {
                let digits = d.parse::<u32>().map_err(|_| "bad uncertainty digits")?;
                Ok(f64::from(digits) * 10f64.powi(e.saturating_sub(decimals)))
            })
            .transpose()?;
        if !value.is_finite() || uncertainty.is_some_and(|u| !u.is_finite()) {
            return Err("CIF number out of range".into());
        }
        Ok(Self { value, uncertainty })
    }
}
