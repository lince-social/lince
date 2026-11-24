//! Content fingerprints of JSON rows.

use std::hash::{DefaultHasher, Hasher};

use serde_json::Value;

/// A 128-bit fingerprint of a JSON value. Object members are combined without
/// regard to their order, so two equal objects have equal fingerprints whatever
/// order their members were inserted in.
///
/// Fingerprints never leave the process; they decide whether a row changed
/// without comparing it field by field. Two different rows share a fingerprint
/// with probability about 2⁻¹²⁸.
pub(crate) fn fingerprint(value: &Value) -> u128 {
    let mut pair = Pair::new();
    pair.value(value);
    pair.finish()
}

struct Pair {
    low: DefaultHasher,
    high: DefaultHasher,
}

impl Pair {
    fn new() -> Self {
        let mut low = DefaultHasher::new();
        let mut high = DefaultHasher::new();
        low.write_u8(0x5a);
        high.write_u8(0xa5);
        Self { low, high }
    }

    fn finish(&self) -> u128 {
        (u128::from(self.high.finish()) << 64) | u128::from(self.low.finish())
    }

    fn u8(&mut self, value: u8) {
        self.low.write_u8(value);
        self.high.write_u8(value);
    }

    fn u64(&mut self, value: u64) {
        self.low.write_u64(value);
        self.high.write_u64(value);
    }

    fn bytes(&mut self, value: &[u8]) {
        self.u64(value.len() as u64);
        self.low.write(value);
        self.high.write(value);
    }

    fn value(&mut self, value: &Value) {
        match value {
            Value::Null => self.u8(0),
            Value::Bool(value) => {
                self.u8(1);
                self.u8(u8::from(*value));
            }
            Value::Number(number) => {
                self.u8(2);
                if let Some(value) = number.as_u64() {
                    self.u8(0);
                    self.u64(value);
                } else if let Some(value) = number.as_i64() {
                    self.u8(1);
                    self.u64(value.cast_unsigned());
                } else {
                    self.u8(2);
                    self.u64(number.as_f64().unwrap_or(f64::NAN).to_bits());
                }
            }
            Value::String(value) => {
                self.u8(3);
                self.bytes(value.as_bytes());
            }
            Value::Array(values) => {
                self.u8(4);
                self.u64(values.len() as u64);
                for value in values {
                    self.value(value);
                }
            }
            Value::Object(members) => {
                self.u8(5);
                self.u64(members.len() as u64);
                let mut sum = 0u128;
                for (name, value) in members {
                    let mut member = Pair::new();
                    member.bytes(name.as_bytes());
                    member.value(value);
                    sum = sum.wrapping_add(member.finish());
                }
                self.u64(sum as u64);
                self.u64((sum >> 64) as u64);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Map, json};

    #[test]
    fn member_order_does_not_matter_and_content_does() {
        let mut forward = Map::new();
        forward.insert("a".into(), json!(1));
        forward.insert("b".into(), json!("two"));
        let mut backward = Map::new();
        backward.insert("b".into(), json!("two"));
        backward.insert("a".into(), json!(1));
        assert_eq!(
            fingerprint(&Value::Object(forward)),
            fingerprint(&Value::Object(backward))
        );
        let distinct = [
            json!(null),
            json!(false),
            json!(0),
            json!(-1),
            json!(1.5),
            json!(""),
            json!("0"),
            json!([]),
            json!([null]),
            json!({}),
            json!({"a": null}),
            json!({"a": ""}),
            json!(["a", "b"]),
            json!(["ab"]),
        ];
        for (index, left) in distinct.iter().enumerate() {
            for right in &distinct[index + 1..] {
                assert_ne!(fingerprint(left), fingerprint(right), "{left} vs {right}");
            }
        }
    }
}
