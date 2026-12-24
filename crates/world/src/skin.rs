pub mod bind;
pub mod bounds;
pub mod fixture;
pub mod gpu;
pub mod rig;
pub mod text;
pub mod topology;

#[cfg(test)]
mod tests;

use std::fmt;

pub use bind::{
    Attachment, Bind, BindError, Deformed, Driver, Influence, Influences, MAX_INFLUENCES, Morph,
    Refused, Surface,
};
pub use rig::{Joint, Pose, Rig, RigError, Xform};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Revision(pub u64);

impl Revision {
    pub fn of(bytes: &[u8]) -> Revision {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for &b in bytes {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        Revision(h)
    }

    pub fn parse(hex: &str) -> Option<Revision> {
        if hex.len() != 16 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        u64::from_str_radix(hex, 16).ok().map(Revision)
    }

    pub fn short(&self) -> String {
        let full = self.to_string();
        full[..8].to_string()
    }
}

impl fmt::Display for Revision {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:016x}", self.0)
    }
}
