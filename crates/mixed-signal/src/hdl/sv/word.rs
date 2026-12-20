//! Four-state packed values. Unknown bits survive slicing, concatenation,
//! bitwise controlling values and conditional merging.
use serde::{Deserialize, Serialize};

pub(super) fn mask(n: u8) -> u64 {
    if n == 0 {
        0
    } else {
        u64::MAX >> 64u8.saturating_sub(n)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Word {
    pub width: u8,
    pub bits: u64,
    pub x: u64,
    pub z: u64,
}
impl Word {
    pub fn unsigned(width: u8, bits: u64) -> Self {
        Self {
            width,
            bits: bits & mask(width),
            x: 0,
            z: 0,
        }
    }
    pub fn unknown(width: u8) -> Self {
        Self {
            width,
            bits: 0,
            x: mask(width),
            z: 0,
        }
    }
    pub fn number(self) -> Option<u64> {
        (self.x | self.z == 0).then_some(self.bits)
    }
    pub fn text(self) -> String {
        (0..self.width)
            .rev()
            .map(|n| {
                let b = 1 << n;
                if self.x & b != 0 {
                    'x'
                } else if self.z & b != 0 {
                    'z'
                } else if self.bits & b != 0 {
                    '1'
                } else {
                    '0'
                }
            })
            .collect()
    }
    pub fn resized(self, width: u8) -> Self {
        let m = mask(width);
        Self {
            width,
            bits: self.bits & m,
            x: self.x & m,
            z: self.z & m,
        }
    }
    pub(super) fn slice(self, start: u8, width: u8) -> Self {
        if start >= self.width || width > self.width - start {
            return Self::unknown(width);
        }
        Self {
            width,
            bits: self.bits >> start,
            x: self.x >> start,
            z: self.z >> start,
        }
        .resized(width)
    }
    pub(super) fn concat(self, tail: Self) -> Self {
        let k = tail.width;
        Self {
            width: self.width + k,
            bits: (self.bits << k) | tail.bits,
            x: (self.x << k) | tail.x,
            z: (self.z << k) | tail.z,
        }
    }
    pub(super) fn not(self) -> Self {
        Self {
            width: self.width,
            bits: mask(self.width) & !(self.bits | self.x | self.z),
            x: self.x | self.z,
            z: 0,
        }
    }
    pub(super) fn boolean(self) -> Self {
        if self.bits != 0 {
            Self::unsigned(1, 1)
        } else if self.x | self.z != 0 {
            Self::unknown(1)
        } else {
            Self::unsigned(1, 0)
        }
    }
    pub(super) fn select(self, a: Self, b: Self) -> Self {
        let width = a.width.max(b.width);
        let (a, b) = (a.resized(width), b.resized(width));
        match self.boolean().number() {
            Some(0) => b,
            Some(_) => a,
            None => {
                let diff = (a.bits ^ b.bits) | (a.x ^ b.x) | (a.z ^ b.z);
                Self {
                    width,
                    bits: a.bits & !diff,
                    x: a.x | diff,
                    z: a.z & !diff,
                }
            }
        }
    }
    pub(super) fn binary(self, op: &str, other: Self, width: u8) -> Self {
        let a = self.bits;
        let b = other.bits;
        let x = self.x | self.z;
        let y = other.x | other.z;
        let bitwise = |bits: u64, unknown: u64| Self {
            width,
            bits: bits & !unknown & mask(width),
            x: unknown & mask(width),
            z: 0,
        };
        let pred = |answer: bool| Self::unsigned(1, u64::from(answer));
        match op {
            "&" => return bitwise(a & b, (x & (b | y)) | (y & (a | x))),
            "|" => return bitwise(a | b, (x & !b) | (y & !a)),
            "^" => return bitwise(a ^ b, x | y),
            "&&" | "||" => {
                return self.boolean().binary(
                    if op == "&&" { "&" } else { "|" },
                    other.boolean(),
                    1,
                );
            }
            "===" | "!==" => {
                return pred((a == b && self.x == other.x && self.z == other.z) == (op == "==="));
            }
            _ => (),
        }
        if matches!(op, "==" | "!=") && (a ^ b) & !(x | y) != 0 {
            return pred(op == "!=");
        }
        if y == 0 && matches!(op, "<<" | ">>") {
            if b >= 64 {
                return Self::unsigned(width, 0);
            }
            let shift = |w: u64| if op == "<<" { w << b } else { w >> b };
            return Self {
                width,
                bits: shift(a),
                x: shift(self.x),
                z: shift(self.z),
            }
            .resized(width);
        }
        if x | y != 0 {
            return Self::unknown(width);
        }
        Self::unsigned(
            width,
            match op {
                "+" => a.wrapping_add(b),
                "-" => a.wrapping_sub(b),
                "*" => a.wrapping_mul(b),
                "/" | "%" if b == 0 => return Self::unknown(width),
                "/" => a / b,
                "%" => a % b,
                "<<" => {
                    if b >= 64 {
                        0
                    } else {
                        a << b
                    }
                }
                ">>" => {
                    if b >= 64 {
                        0
                    } else {
                        a >> b
                    }
                }
                "==" => return pred(a == b),
                "!=" => return pred(a != b),
                ">" => return pred(a > b),
                "<" => return pred(a < b),
                "<=" => return pred(a <= b),
                ">=" => return pred(a >= b),
                _ => return Self::unknown(width),
            },
        )
    }
    pub fn literal(s: &str) -> Result<Self, String> {
        let s = s.replace('_', "");
        let Some((n, body)) = s.split_once('\'') else {
            let v = s.parse::<u32>().map_err(|_| {
                format!("Use an unsigned 32-bit decimal or a sized literal, found {s}.")
            })?;
            return Ok(Self::unsigned(32, u64::from(v)));
        };
        let width = n
            .parse::<u8>()
            .ok()
            .filter(|n| (1..=64).contains(n))
            .ok_or("Choose a literal width between 1 and 64.")?;
        let (radix, digits) = body.split_at_checked(1).ok_or("Missing literal base.")?;
        if digits.is_empty() {
            return Err("Missing literal digits.".into());
        }
        let size = match radix.to_ascii_lowercase().as_str() {
            "b" => 1u32,
            "o" => 3,
            "h" => 4,
            "d" => {
                return Ok(Self::unsigned(
                    width,
                    digits.parse().map_err(|_| "Invalid decimal digits.")?,
                ));
            }
            _ => return Err("Use unsigned binary, octal, decimal or hex.".into()),
        };
        let mut word = Self::unsigned(width, 0);
        for c in digits.chars() {
            word.bits <<= size;
            word.x <<= size;
            word.z <<= size;
            match c {
                'x' | 'X' => word.x |= (1 << size) - 1,
                'z' | 'Z' | '?' => word.z |= (1 << size) - 1,
                _ => {
                    word.bits |= u64::from(
                        c.to_digit(1 << size)
                            .ok_or_else(|| format!("Invalid digit in {s}."))?,
                    )
                }
            }
        }
        let count = (digits.len() as u32) * size;
        if count < u32::from(width) {
            match digits.as_bytes()[0] {
                b'x' | b'X' => word.x |= u64::MAX << count,
                b'z' | b'Z' | b'?' => word.z |= u64::MAX << count,
                _ => {}
            }
        }
        Ok(word.resized(width))
    }
}
