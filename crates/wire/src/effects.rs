//! What the check of a user's effect program found, for the editor (F5, `04c` C8 "check (Prep)";
//! the 3D workstream's W-76, `lince_world::effect::check`; stage DS-83). The check runs off the
//! frame path; its findings reach Content as [`crate::UiEvent::EffectChecked`], keyed by the effect
//! the Program names (its record) and the source revision it checked, so an editor marks the lines
//! of the text it shows and drops a report for an older one.

/// The revision a source is checked at, as the Program names it and an editor recognises it: a hash
/// of the text (64-bit FNV-1a), the same on every thread and in every run. An editor compares it
/// with its own text's to tell a report for the text it shows from one for an older text.
pub fn source_revision(text: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in text.as_bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// One finding of the check: its line and column in the source (from 1) when known, and what is
/// wrong, in words for the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EffectDiagnostic {
    pub line: Option<u32>,
    pub column: Option<u32>,
    pub message: Box<str>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sources_revision_is_its_texts_and_tells_texts_apart() {
        let a = "fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> { return vec4<f32>(1.0); }";
        assert_eq!(source_revision(a), source_revision(&String::from(a)[..]));
        assert_ne!(
            source_revision(a),
            source_revision(&a.replace("1.0", "0.5"))
        );
        assert_eq!(source_revision(""), 0xcbf2_9ce4_8422_2325);
    }
}
