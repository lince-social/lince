//! Pixel formats and modifiers: the fourcc codes the host uses, modifier names for reports, and
//! the `IN_FORMATS` blob of a plane (which modifiers it accepts for which format).

use serde::{Deserialize, Serialize};

/// A DRM fourcc code from its four characters.
pub const fn fourcc(a: u8, b: u8, c: u8, d: u8) -> u32 {
    a as u32 | (b as u32) << 8 | (c as u32) << 16 | (d as u32) << 24
}

pub const XRGB8888: u32 = fourcc(b'X', b'R', b'2', b'4');
pub const ARGB8888: u32 = fourcc(b'A', b'R', b'2', b'4');
pub const XBGR8888: u32 = fourcc(b'X', b'B', b'2', b'4');
pub const ABGR8888: u32 = fourcc(b'A', b'B', b'2', b'4');
pub const XRGB2101010: u32 = fourcc(b'X', b'R', b'3', b'0');
pub const XBGR2101010: u32 = fourcc(b'X', b'B', b'3', b'0');
pub const ABGR16161616F: u32 = fourcc(b'A', b'B', b'4', b'H');
pub const RGB565: u32 = fourcc(b'R', b'G', b'1', b'6');

/// Whether a format carries alpha: `A` in its first or second character (`AR24`, `AB30`, `RA24`,
/// `AYUV`); the `X` formats and YUV planes do not.
pub fn has_alpha(fourcc: u32) -> bool {
    let [a, b, ..] = fourcc.to_le_bytes();
    a == b'A' || b == b'A'
}

/// The buffer has no explicit modifier (the driver's implicit layout).
pub const MOD_INVALID: u64 = 0x00ff_ffff_ffff_ffff;
pub const MOD_LINEAR: u64 = 0;

const VENDOR_INTEL: u64 = 0x01;
const VENDOR_AMD: u64 = 0x02;
const VENDOR_NVIDIA: u64 = 0x03;
const VENDOR_ARM: u64 = 0x08;

const fn intel(v: u64) -> u64 {
    VENDOR_INTEL << 56 | v
}

pub const I915_X_TILED: u64 = intel(1);
pub const I915_Y_TILED: u64 = intel(2);
pub const I915_Y_TILED_GEN12_RC_CCS: u64 = intel(6);
pub const I915_Y_TILED_GEN12_MC_CCS: u64 = intel(7);
pub const I915_Y_TILED_GEN12_RC_CCS_CC: u64 = intel(8);
pub const I915_4_TILED: u64 = intel(9);

/// The four characters of a fourcc, for reports ("XR24").
pub fn fourcc_name(code: u32) -> String {
    let b = code.to_le_bytes();
    if b.iter().all(|c| c.is_ascii_graphic() || *c == b' ') {
        b.iter()
            .map(|&c| c as char)
            .collect::<String>()
            .trim_end()
            .to_string()
    } else {
        format!("{code:#010x}")
    }
}

/// A readable name of a modifier, for reports.
pub fn modifier_name(m: u64) -> String {
    let intel_names = [
        (1, "X_TILED"),
        (2, "Y_TILED"),
        (3, "Yf_TILED"),
        (4, "Y_TILED_CCS"),
        (5, "Yf_TILED_CCS"),
        (6, "Y_TILED_GEN12_RC_CCS"),
        (7, "Y_TILED_GEN12_MC_CCS"),
        (8, "Y_TILED_GEN12_RC_CCS_CC"),
        (9, "4_TILED"),
        (10, "4_TILED_DG2_RC_CCS"),
        (11, "4_TILED_DG2_MC_CCS"),
        (12, "4_TILED_DG2_RC_CCS_CC"),
        (13, "4_TILED_MTL_RC_CCS"),
        (14, "4_TILED_MTL_MC_CCS"),
        (15, "4_TILED_MTL_RC_CCS_CC"),
        (16, "4_TILED_LNL_CCS"),
        (17, "4_TILED_BMG_CCS"),
    ];
    match m {
        MOD_LINEAR => "LINEAR".into(),
        MOD_INVALID => "INVALID".into(),
        _ => {
            let vendor = m >> 56;
            let value = m & 0x00ff_ffff_ffff_ffff;
            match vendor {
                VENDOR_INTEL => intel_names
                    .iter()
                    .find(|(v, _)| *v == value)
                    .map_or_else(|| format!("I915_{value:#x}"), |(_, n)| format!("I915_{n}")),
                VENDOR_AMD => format!("AMD_{value:#x}"),
                VENDOR_NVIDIA => format!("NVIDIA_{value:#x}"),
                VENDOR_ARM => format!("ARM_{value:#x}"),
                _ => format!("{m:#018x}"),
            }
        }
    }
}

/// One format of a plane with the modifiers it accepts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FormatModifiers {
    pub fourcc: u32,
    pub modifiers: Vec<u64>,
}

/// The `IN_FORMATS` blob was malformed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormatsError(pub &'static str);

impl std::fmt::Display for FormatsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "IN_FORMATS blob: {}", self.0)
    }
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    b.get(at..at + 4)
        .map(|s| u32::from_ne_bytes([s[0], s[1], s[2], s[3]]))
}

fn u64_at(b: &[u8], at: usize) -> Option<u64> {
    b.get(at..at + 8)
        .map(|s| u64::from_ne_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]))
}

/// Parses `struct drm_format_modifier_blob` (version 1): a header of six `u32` (version, flags,
/// count_formats, formats_offset, count_modifiers, modifiers_offset), the formats, then entries
/// of `{ u64 formats; u32 offset; u32 pad; u64 modifier; }` where bit `i` of `formats` says that
/// format `offset + i` accepts `modifier`. Formats keep the blob's order; each format's modifiers
/// keep the order of the entries.
pub fn parse_in_formats(blob: &[u8]) -> Result<Vec<FormatModifiers>, FormatsError> {
    let version = u32_at(blob, 0).ok_or(FormatsError("shorter than its header"))?;
    if version != 1 {
        return Err(FormatsError("unknown version"));
    }
    let count_formats = u32_at(blob, 8).ok_or(FormatsError("shorter than its header"))? as usize;
    let formats_offset = u32_at(blob, 12).ok_or(FormatsError("shorter than its header"))? as usize;
    let count_modifiers = u32_at(blob, 16).ok_or(FormatsError("shorter than its header"))? as usize;
    let modifiers_offset =
        u32_at(blob, 20).ok_or(FormatsError("shorter than its header"))? as usize;
    let mut out: Vec<FormatModifiers> = Vec::with_capacity(count_formats);
    for k in 0..count_formats {
        let code =
            u32_at(blob, formats_offset + 4 * k).ok_or(FormatsError("formats run past the end"))?;
        out.push(FormatModifiers {
            fourcc: code,
            modifiers: Vec::new(),
        });
    }
    for k in 0..count_modifiers {
        let at = modifiers_offset + 24 * k;
        let mask = u64_at(blob, at).ok_or(FormatsError("modifiers run past the end"))?;
        let offset =
            u32_at(blob, at + 8).ok_or(FormatsError("modifiers run past the end"))? as usize;
        let modifier = u64_at(blob, at + 16).ok_or(FormatsError("modifiers run past the end"))?;
        for bit in 0..64 {
            if mask & (1u64 << bit) == 0 {
                continue;
            }
            let Some(f) = out.get_mut(offset + bit) else {
                return Err(FormatsError("a modifier names a format past the list"));
            };
            if !f.modifiers.contains(&modifier) {
                f.modifiers.push(modifier);
            }
        }
    }
    Ok(out)
}

/// Encodes a blob in the kernel's layout (for tests and the mock device).
pub fn encode_in_formats(formats: &[FormatModifiers]) -> Vec<u8> {
    let mut mods: Vec<u64> = Vec::new();
    for f in formats {
        for &m in &f.modifiers {
            if !mods.contains(&m) {
                mods.push(m);
            }
        }
    }
    let formats_offset = 24usize;
    let modifiers_offset = formats_offset + 4 * formats.len();
    let mut entries: Vec<(u64, u32, u64)> = Vec::new();
    for &m in &mods {
        for window in 0..formats.len().div_ceil(64) {
            let mut mask = 0u64;
            for (i, f) in formats.iter().enumerate().skip(window * 64).take(64) {
                if f.modifiers.contains(&m) {
                    mask |= 1 << (i - window * 64);
                }
            }
            if mask != 0 {
                entries.push((mask, (window * 64) as u32, m));
            }
        }
    }
    let mut b = Vec::with_capacity(modifiers_offset + 24 * entries.len());
    for v in [
        1u32,
        0,
        formats.len() as u32,
        formats_offset as u32,
        entries.len() as u32,
        modifiers_offset as u32,
    ] {
        b.extend_from_slice(&v.to_ne_bytes());
    }
    for f in formats {
        b.extend_from_slice(&f.fourcc.to_ne_bytes());
    }
    for (mask, offset, m) in entries {
        b.extend_from_slice(&mask.to_ne_bytes());
        b.extend_from_slice(&offset.to_ne_bytes());
        b.extend_from_slice(&0u32.to_ne_bytes());
        b.extend_from_slice(&m.to_ne_bytes());
    }
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fourcc_codes_match_the_kernel() {
        assert_eq!(XRGB8888, 0x3432_5258);
        assert_eq!(ARGB8888, 0x3432_5241);
        assert_eq!(fourcc_name(XRGB8888), "XR24");
        assert_eq!(fourcc_name(ABGR16161616F), "AB4H");
    }

    #[test]
    fn modifiers_have_readable_names() {
        assert_eq!(modifier_name(MOD_LINEAR), "LINEAR");
        assert_eq!(
            modifier_name(I915_Y_TILED_GEN12_RC_CCS),
            "I915_Y_TILED_GEN12_RC_CCS"
        );
        assert_eq!(modifier_name(MOD_INVALID), "INVALID");
        assert_eq!(modifier_name(0x0200_0000_0000_0042), "AMD_0x42");
    }

    #[test]
    fn a_blob_round_trips_with_formats_and_modifier_order_kept() {
        let formats = vec![
            FormatModifiers {
                fourcc: XRGB8888,
                modifiers: vec![I915_X_TILED, I915_Y_TILED, MOD_LINEAR],
            },
            FormatModifiers {
                fourcc: ARGB8888,
                modifiers: vec![I915_X_TILED, MOD_LINEAR],
            },
            FormatModifiers {
                fourcc: RGB565,
                modifiers: vec![MOD_LINEAR],
            },
        ];
        let blob = encode_in_formats(&formats);
        assert_eq!(parse_in_formats(&blob), Ok(formats));
    }

    #[test]
    fn formats_beyond_64_use_a_second_window() {
        let formats: Vec<FormatModifiers> = (0..70u32)
            .map(|i| FormatModifiers {
                fourcc: 0x1000 + i,
                modifiers: if i % 7 == 0 {
                    vec![MOD_LINEAR, I915_X_TILED]
                } else {
                    vec![MOD_LINEAR]
                },
            })
            .collect();
        let parsed = parse_in_formats(&encode_in_formats(&formats)).expect("parses");
        assert_eq!(parsed, formats);
    }

    #[test]
    fn malformed_blobs_are_refused_not_read_past_their_end() {
        assert!(parse_in_formats(&[]).is_err());
        let mut blob = encode_in_formats(&[FormatModifiers {
            fourcc: XRGB8888,
            modifiers: vec![MOD_LINEAR],
        }]);
        blob.truncate(blob.len() - 4);
        assert!(parse_in_formats(&blob).is_err());
        let mut v2 = encode_in_formats(&[]);
        v2[0] = 2;
        assert_eq!(parse_in_formats(&v2), Err(FormatsError("unknown version")));
    }
}
