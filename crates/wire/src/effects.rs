pub fn source_revision(text: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in text.as_bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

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
