//! Exact rationals for the operational calculation (D13.2): quantities, rates, yields, money and
//! working times. A recipe or a scenario computes in rationals and rounds only where it shows a
//! number; nothing here posts.

use std::cmp::Ordering;

/// An exact rational `n / d`, kept in lowest terms with a positive denominator. Every operation
/// is checked: `None` when a part would overflow or a denominator would be zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Q {
    n: i128,
    d: i128,
}

fn gcd(a: i128, b: i128) -> i128 {
    let (mut a, mut b) = (a.unsigned_abs(), b.unsigned_abs());
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    i128::try_from(a).unwrap_or(1).max(1)
}

impl Q {
    pub const ZERO: Q = Q { n: 0, d: 1 };

    /// A whole number.
    pub const fn int(v: i128) -> Q {
        Q { n: v, d: 1 }
    }

    /// `n / d` in lowest terms; `None` for a zero denominator or an extreme part.
    pub fn new(n: i128, d: i128) -> Option<Q> {
        if d == 0 || n == i128::MIN || d == i128::MIN {
            return None;
        }
        let g = gcd(n, d);
        let (mut n, mut d) = (n / g, d / g);
        if d < 0 {
            n = n.checked_neg()?;
            d = d.checked_neg()?;
        }
        Some(Q { n, d })
    }

    pub fn plus(self, o: Q) -> Option<Q> {
        let n = self
            .n
            .checked_mul(o.d)?
            .checked_add(o.n.checked_mul(self.d)?)?;
        Q::new(n, self.d.checked_mul(o.d)?)
    }

    pub fn minus(self, o: Q) -> Option<Q> {
        self.plus(Q {
            n: o.n.checked_neg()?,
            d: o.d,
        })
    }

    pub fn times(self, o: Q) -> Option<Q> {
        Q::new(self.n.checked_mul(o.n)?, self.d.checked_mul(o.d)?)
    }

    /// `self / o`; `None` when `o` is zero.
    pub fn over(self, o: Q) -> Option<Q> {
        if o.n == 0 {
            return None;
        }
        Q::new(self.n.checked_mul(o.d)?, self.d.checked_mul(o.n)?)
    }

    pub fn is_positive(self) -> bool {
        self.n > 0
    }

    /// The whole number at or below it.
    pub fn floor(self) -> i128 {
        self.n.div_euclid(self.d)
    }

    /// It as a whole number, when it is one.
    pub fn whole(self) -> Option<i128> {
        (self.d == 1).then_some(self.n)
    }

    /// Rounded to `places` decimals (half up), as text: "2.00", "-0.50".
    pub fn fixed(self, places: u32) -> String {
        let shown = (|| {
            let scale = 10i128.checked_pow(places)?;
            let num = self.n.checked_mul(scale)?;
            let (mut q, r) = (num.div_euclid(self.d), num.rem_euclid(self.d));
            if r.checked_mul(2)? >= self.d {
                q = q.checked_add(1)?;
            }
            let digits = q.unsigned_abs().to_string();
            let places = usize::try_from(places).ok()?;
            let padded = format!("{digits:0>width$}", width = places + 1);
            let (whole, fraction) = padded.split_at(padded.len() - places);
            let sign = if q < 0 { "-" } else { "" };
            Some(if places == 0 {
                format!("{sign}{whole}")
            } else {
                format!("{sign}{whole}.{fraction}")
            })
        })();
        shown.unwrap_or_else(|| {
            let v = self.n as f64 / self.d as f64;
            format!("{v:.p$}", p = places as usize)
        })
    }
}

impl Ord for Q {
    fn cmp(&self, o: &Q) -> Ordering {
        match (self.n.checked_mul(o.d), o.n.checked_mul(self.d)) {
            (Some(a), Some(b)) => a.cmp(&b),
            _ => (self.n as f64 / self.d as f64).total_cmp(&(o.n as f64 / o.d as f64)),
        }
    }
}

impl PartialOrd for Q {
    fn partial_cmp(&self, o: &Q) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

/// `text` without trailing decimal zeros: "30.000" → "30", "8.500" → "8.5".
pub fn trimmed(text: String) -> String {
    if !text.contains('.') {
        return text;
    }
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// Minor currency units (cents) as major units with thousands separators: "2,900.00".
pub fn money(cents: Q) -> String {
    let text = cents
        .over(Q::int(100))
        .map_or_else(|| "?".to_string(), |v| v.fixed(2));
    let (sign, body) = match text.strip_prefix('-') {
        Some(rest) => ("-", rest.to_string()),
        None => ("", text.clone()),
    };
    let (whole, fraction) = body.split_once('.').unwrap_or((body.as_str(), ""));
    let mut grouped = String::new();
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(c);
    }
    if fraction.is_empty() {
        format!("{sign}{grouped}")
    } else {
        format!("{sign}{grouped}.{fraction}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rationals_stay_exact_and_round_only_when_shown() {
        let yield_ = Q::new(4, 5).unwrap();
        let draw = Q::int(8_000).over(yield_).unwrap();
        assert_eq!(draw, Q::int(10_000));
        assert_eq!(Q::new(2, -4), Q::new(-1, 2));
        assert_eq!(Q::new(1, 0), None);
        assert!(Q::new(1, 3).unwrap() < Q::new(1, 2).unwrap());
        assert_eq!(Q::new(171, 13).unwrap().floor(), 13);
        assert_eq!(Q::new(-1, 2).unwrap().floor(), -1);
        assert_eq!(Q::new(67, 13).unwrap().fixed(2), "5.15");
        assert_eq!(Q::int(2).fixed(2), "2.00");
        assert_eq!(trimmed(Q::int(30).fixed(3)), "30");
        assert_eq!(trimmed(Q::new(17, 2).unwrap().fixed(3)), "8.5");
        assert_eq!(money(Q::int(290_000)), "2,900.00");
        assert_eq!(money(Q::new(5_515_000, 13).unwrap()), "4,242.31");
        assert_eq!(money(Q::ZERO), "0.00");
        assert_eq!(Q::int(i128::MAX).plus(Q::int(1)), None);
    }
}
