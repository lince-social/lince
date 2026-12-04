//! The assertion syntax of the editor (E15–E22) and the text of a chip (E9, E10).
//!
//! `#concept`, an optional `^c_…` pinning the exact concept, an optional target `@slug` or quoted
//! address, an optional `: amount` (an exact decimal, kept as typed) and, after it, an optional
//! `@unit`. Several assertions per entry, separated by `,`, `;`, a line break, or simply by the
//! next concept. Nothing is dropped silently: an entry either parses whole or names its problem.

pub const START: &str = "Start with a concept, for example #depends-on @project";
pub const IDENTITY: &str = "Choose a valid Concept identity";
pub const ADDRESS: &str = "Check the reference address";
pub const UNFINISHED_ADDRESS: &str = "Finish the quoted reference";
pub const NO_AMOUNT: &str = "Enter a quantity after :";
pub const BAD_AMOUNT: &str = "Enter a decimal quantity after :";
pub const NAME: &str = "Enter a concept or slug after # or @";
pub const UNFINISHED_TERM: &str = "Finish the quoted term";
pub const TOO_MANY: &str = "Add at most 40 assertions at a time";

/// Assertions per entry (E22).
pub const MAX_PER_ENTRY: usize = 40;
/// Characters of a concept, slug or unit (E21).
pub const MAX_NAME: usize = 256;
/// Bytes of an address (E18).
pub const MAX_ADDRESS: usize = 8192;

/// One assertion as typed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Entry {
    pub concept: String,
    /// `^c_…`: the exact concept.
    pub pinned: Option<String>,
    /// `@slug`: another Record.
    pub target: Option<String>,
    /// `"…"`: a URI or a path.
    pub address: Option<String>,
    /// The exact decimal, as typed.
    pub amount: Option<String>,
    pub unit: Option<String>,
}

fn is_sep(c: char) -> bool {
    matches!(c, ',' | ';' | '\n')
}

struct P<'a> {
    c: &'a [char],
    i: usize,
}

impl P<'_> {
    fn peek(&self) -> Option<char> {
        self.c.get(self.i).copied()
    }

    fn spaces(&mut self) {
        while self.peek().is_some_and(|c| c.is_whitespace() && c != '\n') {
            self.i += 1;
        }
    }

    /// A quoted run after its opening `"`, with backslash escapes; `None` when unfinished.
    fn quoted(&mut self) -> Option<String> {
        self.i += 1;
        let mut s = String::new();
        while let Some(c) = self.peek() {
            self.i += 1;
            match c {
                '\\' => {
                    let e = self.peek()?;
                    self.i += 1;
                    s.push(e);
                }
                '"' => return Some(s),
                _ => s.push(c),
            }
        }
        None
    }

    /// A concept, slug or unit: quoted, or a run up to whitespace, a separator, `:`, `^` or `"`.
    fn term(&mut self) -> Result<String, &'static str> {
        let s = if self.peek() == Some('"') {
            self.quoted().ok_or(UNFINISHED_TERM)?
        } else {
            let start = self.i;
            while self
                .peek()
                .is_some_and(|c| !(c.is_whitespace() || is_sep(c) || matches!(c, ':' | '^' | '"')))
            {
                self.i += 1;
            }
            let s: String = self.c[start..self.i].iter().collect();
            if s.contains(['#', '@']) {
                return Err(NAME);
            }
            s
        };
        let n = s.chars().count();
        if n == 0 || n > MAX_NAME || s.chars().any(char::is_control) {
            return Err(NAME);
        }
        Ok(s)
    }

    /// A run of characters up to whitespace, a separator or `@`.
    fn word(&mut self) -> String {
        let start = self.i;
        while self
            .peek()
            .is_some_and(|c| !(c.is_whitespace() || is_sep(c) || c == '@'))
        {
            self.i += 1;
        }
        self.c[start..self.i].iter().collect()
    }
}

/// Whether `s` is an exact decimal: an optional `-`, digits without leading zeros, an optional
/// `.` and 1–18 decimals; no exponent (E19).
pub fn is_decimal(s: &str) -> bool {
    let s = s.strip_prefix('-').unwrap_or(s);
    let (int, frac) = match s.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (s, None),
    };
    let int_ok = !int.is_empty()
        && int.bytes().all(|b| b.is_ascii_digit())
        && (int == "0" || !int.starts_with('0'));
    let frac_ok =
        frac.is_none_or(|f| (1..=18).contains(&f.len()) && f.bytes().all(|b| b.is_ascii_digit()));
    int_ok && frac_ok
}

fn valid_concept_id(s: &str) -> bool {
    s.strip_prefix("c_").is_some_and(|r| {
        !r.is_empty()
            && r.len() <= 128
            && r.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    })
}

/// Parses an entry: every assertion in it, or the first problem (E15–E22).
pub fn parse(s: &str) -> Result<Vec<Entry>, &'static str> {
    let chars: Vec<char> = s.chars().collect();
    let mut p = P { c: &chars, i: 0 };
    let mut out: Vec<Entry> = Vec::new();
    loop {
        while p.peek().is_some_and(|c| c.is_whitespace() || is_sep(c)) {
            p.i += 1;
        }
        let Some(c) = p.peek() else { break };
        if matches!(c, '@' | '^' | ':') {
            return Err(START);
        }
        if c == '#' {
            p.i += 1;
        }
        let mut e = Entry {
            concept: p.term()?,
            ..Default::default()
        };
        p.spaces();
        if p.peek() == Some('^') {
            p.i += 1;
            let id = p.word();
            if !valid_concept_id(&id) {
                return Err(IDENTITY);
            }
            e.pinned = Some(id);
        }
        p.spaces();
        match p.peek() {
            Some('@') => {
                p.i += 1;
                e.target = Some(p.term()?);
            }
            Some('"') => {
                let a = p.quoted().ok_or(UNFINISHED_ADDRESS)?;
                if a.is_empty() || a.len() > MAX_ADDRESS || a.chars().any(char::is_control) {
                    return Err(ADDRESS);
                }
                e.address = Some(a);
            }
            _ => {}
        }
        p.spaces();
        if p.peek() == Some(':') {
            p.i += 1;
            p.spaces();
            let q = p.word();
            if q.is_empty() {
                return Err(NO_AMOUNT);
            }
            if !is_decimal(&q) {
                return Err(BAD_AMOUNT);
            }
            e.amount = Some(q);
            p.spaces();
            if p.peek() == Some('@') {
                p.i += 1;
                e.unit = Some(p.term()?);
            }
        }
        out.push(e);
        if out.len() > MAX_PER_ENTRY {
            return Err(TOO_MANY);
        }
    }
    Ok(out)
}

/// A name as a chip shows it: quoted when it holds whitespace or any of `,;:#@"^` (E10).
pub fn show_name(s: &str) -> String {
    if s.is_empty()
        || s.chars()
            .any(|c| c.is_whitespace() || ",;:#@\"^".contains(c))
    {
        let mut q = String::with_capacity(s.len() + 2);
        q.push('"');
        for c in s.chars() {
            if matches!(c, '"' | '\\') {
                q.push('\\');
            }
            q.push(c);
        }
        q.push('"');
        q
    } else {
        s.to_string()
    }
}

/// The text of a chip (E9): `#predicate`, ` @target` or the address in quotes, `: amount`,
/// ` @unit`.
pub fn chip_text(
    predicate: &str,
    target: Option<&str>,
    address: Option<&str>,
    amount: Option<&str>,
    unit: Option<&str>,
) -> String {
    let mut s = format!("#{}", show_name(predicate));
    match (target, address) {
        (Some(t), _) if t.contains('/') => s.push_str(&format!(" {}", show_name_always_quoted(t))),
        (Some(t), _) => s.push_str(&format!(" @{}", show_name(t))),
        (None, Some(a)) => s.push_str(&format!(" {}", show_name_always_quoted(a))),
        (None, None) => {}
    }
    if let Some(q) = amount {
        s.push_str(&format!(": {q}"));
    }
    if let Some(u) = unit {
        s.push_str(&format!(" @{}", show_name(u)));
    }
    s
}

fn show_name_always_quoted(s: &str) -> String {
    let q = show_name(s);
    if q.starts_with('"') {
        q
    } else {
        format!("\"{q}\"")
    }
}

/// The text an entry goes back to the input as (E36): what parses to the same entry.
pub fn entry_text(e: &Entry) -> String {
    let mut s = format!("#{}", show_name(&e.concept));
    if let Some(p) = &e.pinned {
        s.push('^');
        s.push_str(p);
    }
    if let Some(t) = &e.target {
        s.push_str(&format!(" @{}", show_name(t)));
    }
    if let Some(a) = &e.address {
        s.push_str(&format!(" {}", show_name_always_quoted(a)));
    }
    if let Some(q) = &e.amount {
        s.push_str(&format!(": {q}"));
    }
    if let Some(u) = &e.unit {
        s.push_str(&format!(" @{}", show_name(u)));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concepts_links_and_amounts_share_one_input_without_rounding() {
        let v = parse("#planned #depends-on @project, #cost: 9007199254740993.125 @real").unwrap();
        assert_eq!(v.len(), 3);
        assert_eq!(
            v[0],
            Entry {
                concept: "planned".into(),
                ..Default::default()
            }
        );
        assert_eq!(v[1].target.as_deref(), Some("project"));
        assert_eq!(
            v[2].amount.as_deref(),
            Some("9007199254740993.125"),
            "kept exactly as typed"
        );
        assert_eq!(v[2].unit.as_deref(), Some("real"));
        let v = parse("cost: 12 kg").unwrap();
        assert_eq!(
            (v[0].amount.as_deref(), v[1].concept.as_str()),
            (Some("12"), "kg")
        );
        for e in parse("#planned #depends-on @project; #cost: -2.5 @kg\n#tópos").unwrap() {
            assert_eq!(
                parse(&entry_text(&e)).unwrap(),
                vec![e.clone()],
                "the text goes back to the same entry"
            );
        }
    }

    #[test]
    fn incomplete_and_invalid_entries_are_not_silently_dropped() {
        assert_eq!(parse("#"), Err(NAME));
        assert_eq!(parse("@project"), Err(START));
        assert_eq!(parse("#cost:"), Err(NO_AMOUNT));
        assert_eq!(parse("#cost: NaN"), Err(BAD_AMOUNT));
        assert_eq!(parse("#cost: 2 @"), Err(NAME));
        assert_eq!(parse("#planned @project @other"), Err(START));
        assert_eq!(parse("#cost: 007"), Err(BAD_AMOUNT));
        assert_eq!(parse("#cost: 1e3"), Err(BAD_AMOUNT));
        assert_eq!(parse("#cost: 1.1234567890123456789"), Err(BAD_AMOUNT));
        assert_eq!(parse(&vec!["#a"; 41].join(", ")), Err(TOO_MANY));
        assert_eq!(parse(&vec!["#a"; 40].join(", ")).map(|v| v.len()), Ok(40));
        assert_eq!(parse("#x ^d_1"), Err(IDENTITY));
        assert_eq!(parse("#x \"unfinished"), Err(UNFINISHED_ADDRESS));
        assert_eq!(parse("#x \"\""), Err(ADDRESS));
        assert_eq!(parse(&format!("#{}", "a".repeat(257))), Err(NAME));
    }

    #[test]
    fn quoted_terms_identities_and_unicode_are_kept() {
        let v = parse("#\"saved geographic place\" @\"r: one\", #tópos ^c_42 \"https://x.org/a\"")
            .unwrap();
        assert_eq!(v[0].concept, "saved geographic place");
        assert_eq!(v[0].target.as_deref(), Some("r: one"));
        assert_eq!(v[1].pinned.as_deref(), Some("c_42"));
        assert_eq!(v[1].address.as_deref(), Some("https://x.org/a"));
        assert_eq!(parse("#\"unfinished"), Err(UNFINISHED_TERM));
        assert_eq!(
            chip_text("depends on", Some("project"), None, Some("3.0"), Some("kg")),
            "#\"depends on\" @project: 3.0 @kg"
        );
        assert_eq!(
            chip_text("source", None, Some("https://x.org/a"), None, None),
            "#source \"https://x.org/a\""
        );
        assert!(
            is_decimal("0")
                && is_decimal("-0.5")
                && !is_decimal("-")
                && !is_decimal(".5")
                && !is_decimal("5.")
        );
    }
}
