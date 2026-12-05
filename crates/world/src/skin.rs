//! Skinning: a surface bound to a rig (stage 038; contract 11's D11.1, task 11.T07).
//!
//! The authored structure (a [`Rig`]: joints, their parents and rest frames), the reference
//! surface ([`Surface`]), the deformation bind ([`Bind`]: per-vertex influences, corrective
//! morphs and rigid attachments, bound to one rig revision and one topology revision) and the
//! posed state ([`Pose`]) are separate values linked by revision. Linear blend skinning with
//! corrective shapes, as glTF carries it; conservative moving bounds from one sphere per joint,
//! transformed per frame.
//!
//! A bind is used only while it is current: [`topology::check`] compares it with the rig and the
//! surface it is asked to deform. A changed rig or topology makes it stale and comes with an
//! explicit offer ([`topology::Offer`], [`topology::repair`], [`Bind::rebound`]); nothing is
//! remapped until a person accepts the offer, and an ambiguous correspondence needs a choice.
//!
//! | Module | Contents |
//! | --- | --- |
//! | [`rig`] | joints, rest frames, poses and forward kinematics |
//! | [`bind`] | the bind: influences, morphs, attachments; validation, weight edits, deformation |
//! | [`topology`] | the bind against the current rig and surface; correspondence and repair |
//! | [`bounds`] | conservative moving bounds from one sphere per joint |
//! | [`gpu`] | the packed GPU streams, bytes per skinned vertex and the compute shader |
//! | [`text`] | the rig's and the bind's text form, read back within bounds |
//! | [`fixture`] | the fixture arm: rig, surface, bind, topology edits and its clip |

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

/// A content revision: FNV-1a (64 bits) of a canonical byte form. It names a rig, a bind or a
/// topology among the few revisions one character keeps; it is not a security digest.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Revision(pub u64);

impl Revision {
    /// The revision of `bytes`.
    pub fn of(bytes: &[u8]) -> Revision {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for &b in bytes {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        Revision(h)
    }

    /// The revision written as sixteen hexadecimal digits.
    pub fn parse(hex: &str) -> Option<Revision> {
        if hex.len() != 16 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        u64::from_str_radix(hex, 16).ok().map(Revision)
    }

    /// The first eight digits, for display.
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
