//! The signing payloads of the ESP-IDF project, ported to Rust (Ailuros 14, existing projects).
//!
//! A reviewed port of `components/lince_core/protocol.c` (`lince_reading_payload`,
//! `lince_stream_payload`, `lince_json_positive_u64` and the checks they make) and of
//! `lince_decimal_valid` from `components/lince_core/configuration.c`. The bytes a device signs
//! are the bytes the C firmware signed and the Cell verifies: the same domain lines, fields and
//! order. Nothing here signs: the key, its storage and the signer stay explicit gaps of the port
//! (`port.json`), and so do the transport and every driver.
//!
//! One difference from C: a payload fills `out` exactly, with no terminating NUL, so it fits when
//! `out` holds its bytes.

/// Why a payload was not written: the `ESP_ERR_INVALID_ARG` and `ESP_ERR_INVALID_SIZE` of C.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// A field is not in its canonical form.
    InvalidArg,
    /// `out` cannot hold the payload.
    InvalidSize,
}

/// One signed reading, as `lince_reading_payload` takes it.
#[derive(Clone, Copy, Debug)]
pub struct Reading<'a> {
    /// The Cell's audience: 64 lowercase hexadecimal digits.
    pub audience: &'a str,
    /// The enrolled device's record id.
    pub device: &'a str,
    /// The key epoch: a positive decimal no larger than `i64::MAX`, with no leading zero.
    pub epoch: &'a str,
    /// The Signal's record id.
    pub signal: &'a str,
    /// From 1 to `i64::MAX`.
    pub sequence: u64,
    pub issued_at: i64,
    /// A canonical decimal ([`decimal_valid`]).
    pub value: &'a str,
}

/// One stream proof, as `lince_stream_payload` takes it.
#[derive(Clone, Copy, Debug)]
pub struct Stream<'a> {
    pub audience: &'a str,
    pub device: &'a str,
    pub epoch: &'a str,
    pub signal: &'a str,
    /// The Cell's challenge: 64 lowercase hexadecimal digits.
    pub challenge: &'a str,
}

impl Reading<'_> {
    /// Writes the bytes to sign into `out` and returns how many.
    pub fn payload(&self, out: &mut [u8]) -> Result<usize, Refused> {
        if !hex(self.audience)
            || !uid(self.device)
            || !key_epoch(self.epoch)
            || !uid(self.signal)
            || self.sequence == 0
            || i64::try_from(self.sequence).is_err()
            || !decimal_valid(self.value)
        {
            return Err(Refused::InvalidArg);
        }
        let mut o = Out { out, at: 0 };
        o.line(b"lince-ailuros-v1")?;
        o.line(self.audience.as_bytes())?;
        o.line(self.device.as_bytes())?;
        o.line(self.epoch.as_bytes())?;
        o.line(self.signal.as_bytes())?;
        o.unsigned(self.sequence)?;
        o.put(b"\n")?;
        if self.issued_at < 0 {
            o.put(b"-")?;
        }
        o.unsigned(self.issued_at.unsigned_abs())?;
        o.put(b"\n")?;
        o.line(self.value.as_bytes())?;
        Ok(o.at)
    }
}

impl Stream<'_> {
    /// Writes the bytes to sign into `out` and returns how many.
    pub fn payload(&self, out: &mut [u8]) -> Result<usize, Refused> {
        if !hex(self.audience)
            || !uid(self.device)
            || !key_epoch(self.epoch)
            || !uid(self.signal)
            || !hex(self.challenge)
        {
            return Err(Refused::InvalidArg);
        }
        let mut o = Out { out, at: 0 };
        o.line(b"lince-ailuros-stream-v1")?;
        o.line(self.audience.as_bytes())?;
        o.line(self.device.as_bytes())?;
        o.line(self.epoch.as_bytes())?;
        o.line(self.signal.as_bytes())?;
        o.line(self.challenge.as_bytes())?;
        o.line(b"publish")?;
        Ok(o.at)
    }
}

/// Whether `value` is a canonical decimal the Cell stores exactly: an optional `-`, digits with
/// no leading zero, at most 18 fraction digits, and a magnitude within `i128`; never `-0`.
pub fn decimal_valid(value: &str) -> bool {
    let b = value.as_bytes();
    if b.is_empty() || b.len() > 64 || value == "-0" {
        return false;
    }
    let negative = b[0] == b'-';
    let mut i = usize::from(negative);
    if !b.get(i).is_some_and(u8::is_ascii_digit) {
        return false;
    }
    if b[i] == b'0' && b.get(i + 1).is_some_and(u8::is_ascii_digit) {
        return false;
    }
    while b.get(i).is_some_and(u8::is_ascii_digit) {
        i += 1;
    }
    if b.get(i) == Some(&b'.') {
        i += 1;
        let fraction = i;
        if !b.get(i).is_some_and(u8::is_ascii_digit) {
            return false;
        }
        while b.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
        if i - fraction > 18 {
            return false;
        }
    }
    if i != b.len() {
        return false;
    }
    let mut mantissa = [0_u8; 64];
    let mut length = 0;
    for &c in b {
        if c != b'-' && c != b'.' {
            mantissa[length] = c;
            length += 1;
        }
    }
    let mantissa = &mantissa[..length];
    let first = mantissa.iter().position(|&c| c != b'0').unwrap_or(length);
    let significant = &mantissa[first..];
    if negative && significant.is_empty() {
        return false;
    }
    let maximum: &[u8] = if negative {
        b"170141183460469231731687303715884105728"
    } else {
        b"170141183460469231731687303715884105727"
    };
    significant.len() < 39 || (significant.len() == 39 && significant <= maximum)
}

/// Whether the JSON text `json` gives `field` the positive integer `expected`, read in full
/// precision: the first `"field"` is followed by `:`, a number with no leading zero, sign or
/// exponent, and then `,` or `}`. Receipts and frame acknowledgements are checked this way.
pub fn json_positive_u64(json: &str, field: &str, expected: u64) -> bool {
    if field.is_empty()
        || field.len() > 32
        || !field.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return false;
    }
    let b = json.as_bytes();
    let name = field.as_bytes();
    let marker = name.len() + 2;
    let Some(start) = (0..b.len().saturating_sub(marker - 1)).find(|&p| {
        b[p] == b'"' && b.get(p + 1..p + 1 + name.len()) == Some(name) && b[p + marker - 1] == b'"'
    }) else {
        return false;
    };
    let mut i = start + marker;
    let blank = |c: Option<&u8>| matches!(c, Some(b' ' | b'\t' | b'\r' | b'\n'));
    while blank(b.get(i)) {
        i += 1;
    }
    if b.get(i) != Some(&b':') {
        return false;
    }
    i += 1;
    while blank(b.get(i)) {
        i += 1;
    }
    if !matches!(b.get(i), Some(b'1'..=b'9')) {
        return false;
    }
    let mut value: u64 = 0;
    while let Some(&digit) = b.get(i).filter(|c| c.is_ascii_digit()) {
        let Some(next) = value
            .checked_mul(10)
            .and_then(|v| v.checked_add(u64::from(digit - b'0')))
        else {
            return false;
        };
        value = next;
        i += 1;
    }
    if value != expected {
        return false;
    }
    while blank(b.get(i)) {
        i += 1;
    }
    matches!(b.get(i), Some(b',' | b'}'))
}

fn hex(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn uid(value: &str) -> bool {
    value.len() == 28
        && value.starts_with("r_")
        && value.as_bytes()[2..]
            .iter()
            .all(|b| b"0123456789ABCDEFGHJKMNPQRSTVWXYZ".contains(b))
}

fn key_epoch(value: &str) -> bool {
    !value.is_empty()
        && !value.starts_with('0')
        && value.len() <= 19
        && value.bytes().all(|b| b.is_ascii_digit())
        && (value.len() < 19 || value <= "9223372036854775807")
}

/// The payload as it is written, never past the end of `out`.
struct Out<'a> {
    out: &'a mut [u8],
    at: usize,
}

impl Out<'_> {
    fn put(&mut self, bytes: &[u8]) -> Result<(), Refused> {
        let end = self.at.checked_add(bytes.len()).ok_or(Refused::InvalidSize)?;
        self.out
            .get_mut(self.at..end)
            .ok_or(Refused::InvalidSize)?
            .copy_from_slice(bytes);
        self.at = end;
        Ok(())
    }

    fn line(&mut self, bytes: &[u8]) -> Result<(), Refused> {
        self.put(bytes)?;
        self.put(b"\n")
    }

    fn unsigned(&mut self, mut value: u64) -> Result<(), Refused> {
        let mut digits = [0_u8; 20];
        let mut at = digits.len();
        loop {
            at -= 1;
            digits[at] = b'0' + (value % 10) as u8;
            value /= 10;
            if value == 0 {
                break;
            }
        }
        self.put(&digits[at..])
    }
}

/// The cases of `components/lince_core/test/protocol_test.c` this port carries, under their C
/// names. Its fifth case, the provisioned configuration, needs the configuration validation the
/// port leaves as a gap.
#[cfg(test)]
mod tests {
    use super::*;

    const AUDIENCE: &str = "0000000000000000000000000000000000000000000000000000000000000000";
    const DEVICE: &str = "r_00000000000000000000000001";
    const SIGNAL: &str = "r_00000000000000000000000002";

    fn reading<'a>(epoch: &'a str, sequence: u64, value: &'a str) -> Reading<'a> {
        Reading {
            audience: AUDIENCE,
            device: DEVICE,
            epoch,
            signal: SIGNAL,
            sequence,
            issued_at: 1_900_000_000,
            value,
        }
    }

    fn stream<'a>(epoch: &'a str, challenge: &'a str) -> Stream<'a> {
        Stream {
            audience: AUDIENCE,
            device: DEVICE,
            epoch,
            signal: SIGNAL,
            challenge,
        }
    }

    fn written(out: &[u8], length: usize) -> &str {
        core::str::from_utf8(&out[..length]).unwrap()
    }

    /// "numeric canonical payload matches the Rust protocol fixture"
    #[test]
    fn numeric_canonical_payload_matches_the_rust_protocol_fixture() {
        let mut out = [0_u8; 512];
        let length = reading("1", 1, "12.5").payload(&mut out).unwrap();
        assert_eq!(
            written(&out, length),
            "lince-ailuros-v1\n0000000000000000000000000000000000000000000000000000000000000000\n\
             r_00000000000000000000000001\n1\nr_00000000000000000000000002\n1\n1900000000\n12.5\n"
        );
        let length = reading("9223372036854775807", 9_223_372_036_854_775_807, "0")
            .payload(&mut out)
            .unwrap();
        assert!(written(&out, length).contains("9223372036854775807\n1900000000\n"));
        assert_eq!(reading("1", 0, "0").payload(&mut out), Err(Refused::InvalidArg));
        assert_eq!(
            reading("1", 9_223_372_036_854_775_808, "0").payload(&mut out),
            Err(Refused::InvalidArg)
        );
        assert_eq!(reading("1", 1, "0").payload(&mut [0_u8; 8]), Err(Refused::InvalidSize));
    }

    /// "stream proof is domain separated and binds its challenge"
    #[test]
    fn stream_proof_is_domain_separated_and_binds_its_challenge() {
        let mut out = [0_u8; 512];
        let length = stream("1", AUDIENCE).payload(&mut out).unwrap();
        assert_eq!(
            written(&out, length),
            "lince-ailuros-stream-v1\n\
             0000000000000000000000000000000000000000000000000000000000000000\n\
             r_00000000000000000000000001\n1\nr_00000000000000000000000002\n\
             0000000000000000000000000000000000000000000000000000000000000000\npublish\n"
        );
        assert_eq!(stream("01", AUDIENCE).payload(&mut out), Err(Refused::InvalidArg));
        assert_eq!(stream("1", "bad\nchallenge").payload(&mut out), Err(Refused::InvalidArg));
    }

    /// "decimal normalization refuses ambiguous and injected values"
    #[test]
    fn decimal_normalization_refuses_ambiguous_and_injected_values() {
        for valid in ["0", "-1", "12.5", "0.01", "1.0", "0.00"] {
            assert!(decimal_valid(valid), "{valid}");
        }
        for invalid in [
            "-0",
            "01",
            "+1",
            "1e2",
            "-0.00",
            "1\n2",
            ".2",
            "0.0000000000000000001",
            "170141183460469231731687303715884105728",
        ] {
            assert!(!decimal_valid(invalid), "{invalid}");
        }
    }

    /// "receipt and frame acknowledgements preserve full integer precision"
    #[test]
    fn receipt_and_frame_acknowledgements_preserve_full_integer_precision() {
        let max = 9_223_372_036_854_775_807;
        assert!(json_positive_u64("{\"sequence\":9223372036854775807}", "sequence", max));
        assert!(json_positive_u64("{\"sequence\":18446744073709551615}", "sequence", u64::MAX));
        assert!(!json_positive_u64("{\"sequence\":9223372036854775806}", "sequence", max));
        assert!(!json_positive_u64("{\"sequence\":1e3}", "sequence", 1000));
        assert!(!json_positive_u64("{\"sequence\":01}", "sequence", 1));
    }
}
