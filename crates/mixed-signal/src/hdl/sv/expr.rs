use super::*;
#[derive(Debug, Clone)]
pub(super) enum Expr {
    Constant(Word),
    Ref(usize),
    Memory(usize, usize, Box<Expr>),
    Slice(Box<Expr>, u8, u8),
    Index(Box<Expr>, Box<Expr>),
    Join(Vec<Expr>),
    Unary(String, Box<Expr>),
    Bin(String, Box<Expr>, Box<Expr>),
    Mux(Box<Expr>, Box<Expr>, Box<Expr>),
}
fn predicate(op: &str) -> bool {
    matches!(
        op,
        "==" | "!=" | "===" | "!==" | ">=" | "<=" | "<" | ">" | "&&" | "||"
    )
}
impl Expr {
    pub fn reads(&self, ids: &mut BTreeSet<usize>) {
        match self {
            Self::Constant(_) => (),
            Self::Memory(base, count, index) => {
                ids.extend(*base..*base + *count);
                index.reads(ids);
            }
            Self::Ref(i) => {
                ids.insert(*i);
            }
            Self::Slice(a, ..) | Self::Unary(_, a) => a.reads(ids),
            Self::Index(a, b) | Self::Bin(_, a, b) => {
                a.reads(ids);
                b.reads(ids)
            }
            Self::Join(terms) => {
                for t in terms {
                    t.reads(ids)
                }
            }
            Self::Mux(a, b, c) => {
                a.reads(ids);
                b.reads(ids);
                c.reads(ids)
            }
        }
    }
    pub fn width(&self, values: &[Word]) -> Result<u8, String> {
        Ok(match self {
            Self::Constant(v) => v.width,
            Self::Memory(base, _, index) => {
                index.width(values)?;
                values.get(*base).ok_or("Expected a constant.")?.width
            }
            Self::Ref(i) => values.get(*i).ok_or("Expected a constant.")?.width,
            Self::Slice(a, start, n) => {
                if *start + *n > a.width(values)? {
                    return Err("Packed slice exceeds declared width.".into());
                }
                *n
            }
            Self::Index(a, i) => {
                a.width(values)?;
                i.width(values)?;
                1
            }
            Self::Join(terms) => {
                let mut width = 0;
                for t in terms {
                    width += t.width(values)?;
                    if width > 64 {
                        return Err("Concatenation exceeds 64 bits.".into());
                    }
                }
                width
            }
            Self::Unary(op, a) => {
                let n = a.width(values)?;
                if op == "!" { 1 } else { n }
            }
            Self::Bin(op, a, b) => {
                let n = a.width(values)?;
                let m = b.width(values)?;
                if predicate(op) {
                    1
                } else if matches!(op.as_str(), "<<" | ">>") {
                    n
                } else {
                    n.max(m)
                }
            }
            Self::Mux(test, a, b) => {
                test.width(values)?;
                a.width(values)?.max(b.width(values)?)
            }
        })
    }
    /// Assignment width propagates through arithmetic. Concatenations,
    /// literal slices and shift counts are self-determined.
    pub fn eval(&self, v: &[Word], context: u8) -> Word {
        let width = |a: &Self| a.width(v).unwrap_or(1);
        match self {
            Self::Memory(base, count, index) => match index.eval(v, 0).number() {
                Some(n) if n < *count as u64 => v[*base + n as usize],
                _ => Word::unknown(v[*base].width),
            },
            Self::Ref(i) => v[*i],
            Self::Constant(n) => *n,
            Self::Slice(a, start, bits) => a.eval(v, 0).slice(*start, *bits),
            Self::Index(a, index) => {
                let Some(start) = index.eval(v, 0).number().filter(|n| *n < 64) else {
                    return Word::unknown(1);
                };
                a.eval(v, 0).slice(start as u8, 1)
            }
            Self::Join(terms) => {
                let mut word = terms[0].eval(v, 0);
                for a in &terms[1..] {
                    let tail = a.eval(v, 0);
                    if word.width + tail.width > 64 {
                        return Word::unknown(64);
                    }
                    word = word.concat(tail)
                }
                word
            }
            Self::Unary(op, a) => {
                if op == "!" {
                    return a.eval(v, 0).boolean().not();
                }
                let n = context.max(width(a));
                let arg = a.eval(v, n).resized(n);
                match op.as_str() {
                    "~" => arg.not(),
                    "-" => Word::unsigned(n, 0).binary("-", arg, n),
                    _ => arg,
                }
            }
            Self::Bin(op, a, b) => {
                let (n, m) = if matches!(op.as_str(), "&&" | "||") {
                    (width(a), width(b))
                } else if matches!(op.as_str(), "<<" | ">>") {
                    (context.max(width(a)), width(b))
                } else {
                    let common =
                        width(a)
                            .max(width(b))
                            .max(if predicate(op) { 0 } else { context });
                    (common, common)
                };
                a.eval(v, n).resized(n).binary(
                    op,
                    b.eval(v, m).resized(m),
                    if predicate(op) { 1 } else { n },
                )
            }
            Self::Mux(test, a, b) => {
                let n = context.max(width(a)).max(width(b));
                test.eval(v, 0)
                    .select(a.eval(v, n).resized(n), b.eval(v, n).resized(n))
            }
        }
    }
}
