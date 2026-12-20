//! Deliberately small SystemVerilog grammar. Unsupported tokens fail at
//! their source position, never in the middle of a vector sweep.
use super::*;
#[derive(Debug, Clone)]
pub(super) struct Token {
    pub line: usize,
    pub text: String,
}
pub(super) fn lex(source: &str) -> Result<Vec<Token>, String> {
    if source.len() > 512 * 1024 || !source.is_ascii() {
        return Err("Native elaboration accepts an ASCII module library up to 512 KiB.".into());
    }
    let bytes = source.as_bytes();
    let (mut tokens, mut line, mut i) = (Vec::new(), 1, 0);
    while i < bytes.len() {
        let s = &source[i..];
        let first = bytes[i];
        if first.is_ascii_whitespace() {
            line += usize::from(first == b'\n');
            i += 1;
            continue;
        }
        if s.starts_with("//") || s.starts_with("`timescale") {
            i += s.find('\n').unwrap_or(s.len());
            continue;
        }
        if s.starts_with("/*") {
            let count = s[2..]
                .find("*/")
                .ok_or_else(|| format!("Line {line} · unterminated comment."))?
                + 4;
            line += s[..count].matches('\n').count();
            i += count;
            continue;
        }
        let begin = i;
        if first.is_ascii_alphabetic() || first == b'_' {
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || b"_$".contains(&bytes[i]))
            {
                i += 1
            }
        } else if first.is_ascii_digit() {
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || b"_'".contains(&bytes[i]))
            {
                i += 1
            }
        } else if let Some(op) = ["===", "!==", "<<", ">>", "==", "!=", "<=", ">=", "&&", "||"]
            .iter()
            .find(|op| s.starts_with(**op))
        {
            i += op.len()
        } else if b"@()[].:;,#?&|^!+-~*/%{}=<>".contains(&first) {
            i += 1
        } else {
            return Err(format!(
                "Line {line} · unsupported character {}.",
                first as char
            ));
        }
        if tokens.len() >= 65536 || i - begin > 160 {
            return Err(format!("Line {line} · source exceeds the token budget."));
        }
        tokens.push(Token {
            line,
            text: source[begin..i].into(),
        });
    }
    Ok(tokens)
}
pub(super) fn modules(tokens: &[Token]) -> Result<BTreeMap<String, &[Token]>, String> {
    let mut rest = tokens;
    let mut names = BTreeMap::new();
    while let Some(t) = rest.first() {
        if t.text != "module" {
            return Err(format!(
                "Line {} · expected module, found {}.",
                t.line, t.text
            ));
        }
        let last = rest
            .iter()
            .position(|x| x.text == "endmodule")
            .ok_or_else(|| format!("Line {} · missing endmodule.", t.line))?;
        let name = &rest[1].text;
        if last < 3 || !identifier(name) || names.insert(name.clone(), &rest[2..last]).is_some() {
            return Err(format!("Line {} · use a unique module identifier.", t.line));
        }
        rest = &rest[last + 1..];
    }
    Ok(names)
}
pub fn identifier(word: &str) -> bool {
    word.len() <= 96
        && word
            .as_bytes()
            .first()
            .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_')
        && word
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'$')
}
pub(super) struct Parser<'a> {
    pub tokens: &'a [Token],
    pub locals: BTreeMap<String, usize>,
    pub arrays: BTreeMap<String, (usize, usize)>,
    pub instances: BTreeSet<String>,
    pub constants: BTreeMap<String, Word>,
    pub prefix: String,
    pub fallback: usize,
}
impl<'a> Parser<'a> {
    pub fn new(tokens: &'a [Token], prefix: String) -> Self {
        Self {
            tokens,
            locals: BTreeMap::new(),
            arrays: BTreeMap::new(),
            instances: BTreeSet::new(),
            constants: BTreeMap::new(),
            prefix,
            fallback: tokens.last().map_or(1, |t| t.line),
        }
    }
    pub fn line(&self) -> usize {
        self.tokens.first().map_or(self.fallback, |t| t.line)
    }
    pub fn head(&self) -> &str {
        self.tokens.first().map_or("", |t| t.text.as_str())
    }
    pub fn eat(&mut self, s: &str) -> bool {
        if !self.tokens.is_empty() && self.head() == s {
            self.tokens = &self.tokens[1..];
            true
        } else {
            false
        }
    }
    pub fn next(&mut self) -> Result<&'a str, String> {
        let Some((t, rest)) = self.tokens.split_first() else {
            return Err(self.error("unexpected end of module"));
        };
        self.tokens = rest;
        Ok(t.text.as_str())
    }
    pub fn expect(&mut self, s: &str) -> Result<(), String> {
        if self.eat(s) {
            Ok(())
        } else {
            Err(self.error(&format!("expected {s}")))
        }
    }
    pub fn error(&self, why: &str) -> String {
        format!("Line {} · {why} near {:?}.", self.line(), self.head())
    }
    pub fn ident(&mut self) -> Result<String, String> {
        if !identifier(self.head())
            || matches!(
                self.head(),
                "signed"
                    | "wire"
                    | "logic"
                    | "reg"
                    | "integer"
                    | "real"
                    | "input"
                    | "output"
                    | "always"
                    | "always_ff"
                    | "int"
                    | "parameter"
                    | "localparam"
                    | "begin"
                    | "end"
                    | "if"
                    | "else"
                    | "posedge"
                    | "negedge"
                    | "unsigned"
                    | "module"
                    | "endmodule"
                    | "assign"
                    | "inout"
            )
        {
            return Err(self.error("expected an unsigned signal identifier"));
        }
        Ok(self.next()?.into())
    }
    pub fn index(&self, name: &str) -> Result<usize, String> {
        if self.arrays.contains_key(name) {
            return Err(self.error("index each unpacked memory access"));
        }
        self.locals
            .get(name)
            .copied()
            .ok_or_else(|| self.error(&format!("declare {name} before its use")))
    }
    pub fn integer(&mut self, limit: u64) -> Result<u64, String> {
        let expr = self.expression()?;
        let mut ids = BTreeSet::new();
        expr.reads(&mut ids);
        if !ids.is_empty() {
            return Err(self.error("expected a constant expression"));
        }
        expr.width(&[])?;
        expr.eval(&[], 0)
            .number()
            .filter(|n| *n <= limit)
            .ok_or_else(|| self.error("constant outside the supported range"))
    }
    pub fn width(&mut self) -> Result<u8, String> {
        if !self.eat("[") {
            return Ok(1);
        }
        let high = self.integer(63)?;
        self.expect(":")?;
        if self.integer(63)? != 0 {
            return Err(self.error("use zero-based descending packed ranges"));
        }
        self.expect("]")?;
        Ok(high as u8 + 1)
    }
    pub fn expression(&mut self) -> Result<Expr, String> {
        let mut left = 256;
        self.expr(0, 0, &mut left)
    }
    fn expr(&mut self, min: u8, depth: usize, left: &mut usize) -> Result<Expr, String> {
        if depth >= 48 || *left == 0 {
            return Err(self.error("expression exceeds native size or depth"));
        }
        *left -= 1;
        let first = self.next()?;
        let mut a = match first {
            "(" => {
                let e = self.expr(0, depth + 1, left)?;
                self.expect(")")?;
                e
            }
            "{" => {
                let mut fields = vec![self.expr(0, depth + 1, left)?];
                while self.eat(",") {
                    fields.push(self.expr(0, depth + 1, left)?)
                }
                self.expect("}")?;
                Expr::Join(fields)
            }
            "~" | "!" | "-" | "+" => {
                Expr::Unary(first.into(), Box::new(self.expr(12, depth + 1, left)?))
            }
            n if n.as_bytes()[0].is_ascii_digit() => {
                Expr::Constant(Word::literal(n).map_err(|e| self.error(&e))?)
            }
            s if self.constants.contains_key(s) => Expr::Constant(self.constants[s]),
            name if self.arrays.contains_key(name) => {
                let (base, count) = self.arrays[name];
                self.expect("[")?;
                let index = self.expr(0, depth + 1, left)?;
                self.expect("]")?;
                Expr::Memory(base, count, Box::new(index))
            }
            name => Expr::Ref(self.index(name)?),
        };
        if self.eat("[") {
            let index = self.expr(0, depth + 1, left)?;
            if self.eat(":") {
                let mut ids = BTreeSet::new();
                index.reads(&mut ids);
                if !ids.is_empty() {
                    return Err(self.error("use a constant packed slice"));
                }
                index.width(&[])?;
                let high = index
                    .eval(&[], 0)
                    .number()
                    .filter(|n| *n < 64)
                    .ok_or_else(|| self.error("invalid most significant bit"))?
                    as u8;
                let low = self.expr(0, depth + 1, left)?;
                low.width(&[])?;
                let low = low
                    .eval(&[], 0)
                    .number()
                    .filter(|x| *x < 64)
                    .ok_or_else(|| self.error("use a constant low bit"))?
                    as u8;
                if low > high {
                    return Err(self.error("invalid packed range"));
                }
                a = Expr::Slice(Box::new(a), low, high - low + 1);
            } else {
                a = Expr::Index(Box::new(a), Box::new(index))
            }
            self.expect("]")?;
        }
        loop {
            let prec = match self.head() {
                "||" => 1,
                "&&" => 2,
                "|" => 3,
                "^" => 4,
                "&" => 5,
                "==" | "!=" | "===" | "!==" => 6,
                "<" | ">" | "<=" | ">=" => 7,
                "<<" | ">>" => 8,
                "+" | "-" => 9,
                "*" | "/" | "%" => 10,
                _ => break,
            };
            if prec < min {
                break;
            }
            let op = self.next()?;
            let b = self.expr(prec + 1, depth + 1, left)?;
            a = Expr::Bin(op.into(), Box::new(a), Box::new(b))
        }
        if min == 0 && self.eat("?") {
            let yes = self.expr(0, depth + 1, left)?;
            self.expect(":")?;
            let no = self.expr(0, depth + 1, left)?;
            a = Expr::Mux(Box::new(a), Box::new(yes), Box::new(no))
        }
        Ok(a)
    }
}
