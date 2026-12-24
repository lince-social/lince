use std::fmt;

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Digest(pub [u8; 32]);

impl Digest {
    pub fn of_bytes(bytes: &[u8]) -> Digest {
        Digest(*blake3::hash(bytes).as_bytes())
    }

    pub fn to_hex(&self) -> String {
        let mut out = String::with_capacity(64);
        for byte in self.0 {
            out.push(char::from(HEX[usize::from(byte >> 4)]));
            out.push(char::from(HEX[usize::from(byte & 0x0F)]));
        }
        out
    }

    pub fn from_hex(text: &str) -> Option<Digest> {
        let (pairs, rest) = text.as_bytes().as_chunks::<2>();
        if pairs.len() != 32 || !rest.is_empty() {
            return None;
        }
        let mut out = [0u8; 32];
        for (byte, [high, low]) in out.iter_mut().zip(pairs) {
            *byte = (nibble(*high)? << 4) | nibble(*low)?;
        }
        Some(Digest(out))
    }
}

impl fmt::Debug for Digest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let hex = self.to_hex();
        write!(f, "Digest({})", &hex[..12])
    }
}

impl fmt::Display for Digest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

const HEX: &[u8; 16] = b"0123456789abcdef";

fn nibble(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    }
}

const VALUE_DOMAIN: &str = "lince-incremental 2026-12-05 value";

pub struct ContentHasher(blake3::Hasher);

impl ContentHasher {
    pub fn new(domain: &str) -> ContentHasher {
        ContentHasher(blake3::Hasher::new_derive_key(domain))
    }

    pub fn bytes(&mut self, bytes: &[u8]) -> &mut ContentHasher {
        self.0.update(bytes);
        self
    }

    pub fn u8(&mut self, value: u8) -> &mut ContentHasher {
        self.bytes(&[value])
    }

    pub fn u32(&mut self, value: u32) -> &mut ContentHasher {
        self.bytes(&value.to_le_bytes())
    }

    pub fn u64(&mut self, value: u64) -> &mut ContentHasher {
        self.bytes(&value.to_le_bytes())
    }

    pub fn u128(&mut self, value: u128) -> &mut ContentHasher {
        self.bytes(&value.to_le_bytes())
    }

    pub fn f64(&mut self, value: f64) -> &mut ContentHasher {
        self.u64(value.to_bits())
    }

    pub fn str(&mut self, value: &str) -> &mut ContentHasher {
        self.u64(value.len() as u64).bytes(value.as_bytes())
    }

    pub fn digest(&mut self, value: &Digest) -> &mut ContentHasher {
        self.bytes(&value.0)
    }

    pub fn finish(&self) -> Digest {
        Digest(*self.0.finalize().as_bytes())
    }
}

pub trait Content {
    fn feed(&self, hasher: &mut ContentHasher);

    fn digest(&self) -> Digest {
        let mut hasher = ContentHasher::new(VALUE_DOMAIN);
        self.feed(&mut hasher);
        hasher.finish()
    }
}

impl Content for () {
    fn feed(&self, _hasher: &mut ContentHasher) {}
}

impl Content for bool {
    fn feed(&self, hasher: &mut ContentHasher) {
        hasher.u8(u8::from(*self));
    }
}

impl Content for u32 {
    fn feed(&self, hasher: &mut ContentHasher) {
        hasher.u32(*self);
    }
}

impl Content for u64 {
    fn feed(&self, hasher: &mut ContentHasher) {
        hasher.u64(*self);
    }
}

impl Content for u128 {
    fn feed(&self, hasher: &mut ContentHasher) {
        hasher.u128(*self);
    }
}

impl Content for f64 {
    fn feed(&self, hasher: &mut ContentHasher) {
        hasher.f64(*self);
    }
}

impl Content for str {
    fn feed(&self, hasher: &mut ContentHasher) {
        hasher.str(self);
    }
}

impl Content for String {
    fn feed(&self, hasher: &mut ContentHasher) {
        hasher.str(self);
    }
}

impl Content for Digest {
    fn feed(&self, hasher: &mut ContentHasher) {
        hasher.digest(self);
    }
}

impl<T: Content, const N: usize> Content for [T; N] {
    fn feed(&self, hasher: &mut ContentHasher) {
        for item in self {
            item.feed(hasher);
        }
    }
}

impl<T: Content> Content for [T] {
    fn feed(&self, hasher: &mut ContentHasher) {
        hasher.u64(self.len() as u64);
        for item in self {
            item.feed(hasher);
        }
    }
}

impl<T: Content> Content for Vec<T> {
    fn feed(&self, hasher: &mut ContentHasher) {
        self.as_slice().feed(hasher);
    }
}

impl<T: Content> Content for Option<T> {
    fn feed(&self, hasher: &mut ContentHasher) {
        match self {
            None => {
                hasher.u8(0);
            }
            Some(value) => {
                hasher.u8(1);
                value.feed(hasher);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_round_trips() {
        let digest = Digest::of_bytes(b"bracket");
        assert_eq!(Digest::from_hex(&digest.to_hex()), Some(digest));
        assert_eq!(Digest::from_hex("zz"), None);
    }

    #[test]
    fn a_subnanometre_change_is_a_change() {
        let a = 1.0f64;
        let b = 1.0f64 + 1e-12;
        assert_ne!(a.digest(), b.digest());
        assert_ne!(0.0f64.digest(), (-0.0f64).digest());
        assert_eq!([1.0f64, 2.0].digest(), [1.0f64, 2.0].digest());
    }

    #[test]
    fn stored_bytes_hash_as_plain_blake3() {
        assert_eq!(Digest::of_bytes(b"abc").0, *blake3::hash(b"abc").as_bytes());
    }
}
