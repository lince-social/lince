//! Persistent ids.

use std::cell::Cell;
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// A persistent id: saved, shared between devices, written in the journal (`02a` §2.1).
///
/// The layout is that of a version-7 UUID: 48 bits of Unix time in milliseconds, so ids sort by
/// creation time; a 12-bit counter that keeps ids made by one process strictly increasing within
/// a millisecond; 62 random bits that keep ids from different processes and devices apart.
/// Runtime handles (rows, slots) are never saved; only `Pid`s are (R17).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Pid(pub u128);

impl Pid {
    /// The nil id: "no entity". Settings keyed by it are global.
    pub const NIL: Pid = Pid(0);

    /// A fresh id, strictly greater than every id this process made before.
    pub fn generate() -> Pid {
        let (ms, counter) = next_stamp();
        Pid::from_parts(ms, counter, random_62())
    }

    /// Assembles an id from its time, counter and random parts.
    pub fn from_parts(unix_ms: u64, counter: u16, random: u64) -> Pid {
        let ms = u128::from(unix_ms & 0xFFFF_FFFF_FFFF);
        let counter = u128::from(counter & 0x0FFF);
        let random = u128::from(random & 0x3FFF_FFFF_FFFF_FFFF);
        Pid(ms << 80 | 0x7 << 76 | counter << 64 | 0b10 << 62 | random)
    }

    /// Whether this is [`Pid::NIL`].
    pub fn is_nil(self) -> bool {
        self.0 == 0
    }

    /// The creation time in Unix milliseconds, for ids made by [`Pid::generate`].
    pub fn unix_ms(self) -> u64 {
        (self.0 >> 80) as u64
    }

    /// The id a 26-digit Crockford ULID spells (the text ids of the first model format, after
    /// their prefix); `None` for other text or a value above 128 bits.
    pub fn from_ulid(text: &str) -> Option<Pid> {
        if text.len() != 26 {
            return None;
        }
        let mut value = 0u128;
        for (i, byte) in text.bytes().enumerate() {
            let digit = ULID_DIGITS.iter().position(|d| *d == byte)? as u128;
            if i == 0 && digit > 7 {
                return None;
            }
            value = value << 5 | digit;
        }
        Some(Pid(value))
    }

    /// The id as a 26-digit Crockford ULID.
    pub fn ulid(self) -> String {
        (0..26)
            .rev()
            .map(|i| char::from(ULID_DIGITS[((self.0 >> (i * 5)) & 31) as usize]))
            .collect()
    }
}

/// The digits of a Crockford base-32 ULID.
const ULID_DIGITS: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

impl fmt::Debug for Pid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl fmt::Display for Pid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let v = self.0;
        write!(
            f,
            "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
            (v >> 96) as u32,
            (v >> 80) as u16,
            (v >> 64) as u16,
            (v >> 48) as u16,
            (v & 0xFFFF_FFFF_FFFF) as u64
        )
    }
}

/// (Unix ms << 12 | counter) of the last id made by this process.
static LAST_STAMP: AtomicU64 = AtomicU64::new(0);

fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// The next (millisecond, counter) pair: strictly increasing across all threads of the process,
/// even when the wall clock steps back.
fn next_stamp() -> (u64, u16) {
    let now = unix_ms();
    let mut last = LAST_STAMP.load(Ordering::Relaxed);
    loop {
        let (last_ms, last_counter) = (last >> 12, last & 0x0FFF);
        let next = if now > last_ms {
            now << 12
        } else if last_counter < 0x0FFF {
            last_ms << 12 | (last_counter + 1)
        } else {
            (last_ms + 1) << 12
        };
        match LAST_STAMP.compare_exchange_weak(last, next, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return (next >> 12, (next & 0x0FFF) as u16),
            Err(seen) => last = seen,
        }
    }
}

thread_local! {
    static RNG: Cell<u64> = Cell::new(seed());
}

fn seed() -> u64 {
    getrandom::u64().unwrap_or_else(|_| {
        let id = format!("{:?}", std::thread::current().id());
        let mut h = unix_ms() ^ 0x9E37_79B9_7F4A_7C15;
        for b in id.bytes() {
            h = (h ^ u64::from(b)).wrapping_mul(0x100_0000_01B3);
        }
        h
    })
}

/// 62 random bits from a per-thread SplitMix64 stream seeded by the OS.
fn random_62() -> u64 {
    RNG.with(|state| {
        let mut z = state.get().wrapping_add(0x9E37_79B9_7F4A_7C15);
        state.set(z);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        (z ^ (z >> 31)) & 0x3FFF_FFFF_FFFF_FFFF
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn ids_increase_and_are_distinct_across_threads() {
        let handles: Vec<_> = (0..4)
            .map(|_| {
                std::thread::spawn(|| {
                    let ids: Vec<Pid> = (0..20_000).map(|_| Pid::generate()).collect();
                    assert!(
                        ids.windows(2).all(|w| w[0] < w[1]),
                        "ids of one thread increase"
                    );
                    ids
                })
            })
            .collect();
        let mut all = HashSet::new();
        for h in handles {
            for id in h.join().expect("thread") {
                assert!(all.insert(id), "duplicate id {id}");
            }
        }
    }

    #[test]
    fn ulids_read_and_spell_back() {
        let text = "01M821ZMAH9S7R5KZQ5Z7X09NW";
        let pid = Pid::from_ulid(text).expect("a ULID");
        assert_eq!(pid.ulid(), text);
        assert_eq!(
            Pid::from_ulid("81M821ZMAH9S7R5KZQ5Z7X09NW"),
            None,
            "above 128 bits"
        );
        assert_eq!(Pid::from_ulid("01M821ZMAH9S7R5KZQ5Z7X09N"), None);
        assert_eq!(
            Pid::from_ulid("01M821ZMAH9S7R5KZQ5Z7X09NU"),
            None,
            "U is no digit"
        );
        assert_eq!(Pid(u128::MAX).ulid().len(), 26);
    }

    #[test]
    fn layout_is_a_version_7_uuid() {
        let id = Pid::from_parts(0x0123_4567_89AB, 0xFFF, u64::MAX);
        let text = id.to_string();
        assert_eq!(&text[..13], "01234567-89ab");
        assert_eq!(&text[14..15], "7", "version nibble");
        assert!(
            matches!(&text[19..20], "8" | "9" | "a" | "b"),
            "variant bits"
        );
        assert_eq!(id.unix_ms(), 0x0123_4567_89AB);
        let now = Pid::generate();
        assert!(now.unix_ms() > 1_700_000_000_000);
    }
}
