//! An effect's numeric readings on their way to the Stage (render's DR-113).
//!
//! A shader effect binds up to eight numbers (a Record's quantity, an extension's field, a
//! reading of another Record) to slots its program reads as `numeric0`, `numeric1` and the
//! presence flags `present0`, `present1`. The Program resolves them; the Stage hands them to the
//! effect's tile program as data, so a reading that changes draws a new image with the same
//! pipeline instead of making a new program.
//!
//! **They travel with the program's text**, as one comment line ([`marked`], [`split`]): what
//! the Program and Content hand the Stage for an effect is its program's text (an item's
//! effect, a material's, a preview inside an item), and the volume mode's steps travel the same
//! way. The Stage takes the line off before it looks for the program by its text, so two texts
//! that differ only in their readings are one program. A comment after the user's last line
//! changes no line number and nothing the check reads.
//!
//! **Gated** ([`enabled`]: `lince_wire::unvalidated`, path `effect-inputs`). With the gate off
//! the Program writes no line and the Stage reads none: a program's text is what it was.

use std::borrow::Cow;

/// The numeric slots of an effect.
pub const SLOTS: usize = 8;

/// The readings of an effect's numeric slots, in slot order, and whether each is there (1) or
/// missing (0): a present zero is a reading.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EffectInputs {
    pub numeric: [f32; SLOTS],
    pub present: [u32; SLOTS],
}

impl EffectInputs {
    /// `numeric` and `present` as an effect may read them: a value that is no finite number is 0,
    /// a missing slot's value is 0, and a flag is 0 or 1.
    pub fn new(numeric: [f32; SLOTS], present: [u32; SLOTS]) -> EffectInputs {
        let present = present.map(|p| u32::from(p != 0));
        let numeric = std::array::from_fn(|i| {
            if present[i] == 1 && numeric[i].is_finite() {
                numeric[i]
            } else {
                0.0
            }
        });
        EffectInputs { numeric, present }
    }

    /// No slot has a reading: what an effect without bindings reads.
    pub fn is_empty(&self) -> bool {
        self.present.iter().all(|p| *p == 0)
    }
}

/// Whether effects take their readings as data in this process: the gate of unvalidated GPU
/// paths is open.
pub fn enabled() -> bool {
    crate::unvalidated::allows(crate::unvalidated::path::EFFECT_INPUTS)
}

/// The comment line that carries an effect's readings: the eight values as the bits of their
/// `f32`s, then the presence flags as one byte (bit `i` is slot `i`), all in hexadecimal.
const MARK: &str = "\n// lince:inputs ";

/// `program` with the line that carries `inputs` after its last line.
pub fn marked(program: &str, inputs: &EffectInputs) -> String {
    let inputs = EffectInputs::new(inputs.numeric, inputs.present);
    let mut out = String::with_capacity(program.len() + MARK.len() + SLOTS * 9 + 2);
    out.push_str(program);
    out.push_str(MARK);
    for v in inputs.numeric {
        out.push_str(&format!("{:08x} ", v.to_bits()));
    }
    let flags = inputs
        .present
        .iter()
        .enumerate()
        .fold(0u8, |f, (i, p)| f | (u8::from(*p != 0) << i));
    out.push_str(&format!("{flags:02x}"));
    out
}

/// `program` without its readings line, and the readings it carried: the last such line of the
/// text, whole (eight words of eight hexadecimal digits and one of two, single spaces, nothing
/// else up to the end of the line). A text with no such line, or with one that does not read, is
/// returned as it is with no readings.
pub fn split(program: &str) -> (Cow<'_, str>, Option<EffectInputs>) {
    let Some(at) = program.rfind(MARK) else {
        return (Cow::Borrowed(program), None);
    };
    let body = at + MARK.len();
    let end = program[body..]
        .find('\n')
        .map_or(program.len(), |n| body + n);
    let Some(inputs) = read(&program[body..end]) else {
        return (Cow::Borrowed(program), None);
    };
    let mut text = String::with_capacity(program.len() - (end - at));
    text.push_str(&program[..at]);
    text.push_str(&program[end..]);
    (Cow::Owned(text), Some(inputs))
}

/// The readings of one line's words.
fn read(line: &str) -> Option<EffectInputs> {
    let mut words = line.split(' ');
    let mut numeric = [0.0f32; SLOTS];
    for v in &mut numeric {
        let word = words
            .next()
            .filter(|w| w.len() == 8 && w.bytes().all(|b| b.is_ascii_hexdigit()))?;
        *v = f32::from_bits(u32::from_str_radix(word, 16).ok()?);
    }
    let word = words
        .next()
        .filter(|w| w.len() == 2 && w.bytes().all(|b| b.is_ascii_hexdigit()))?;
    let flags = u8::from_str_radix(word, 16).ok()?;
    if words.next().is_some() {
        return None;
    }
    Some(EffectInputs::new(
        numeric,
        std::array::from_fn(|i| u32::from(flags >> i & 1)),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_readings_travel_as_one_comment_line_and_come_off_whole() {
        let text = "fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> { return vec4<f32>(1.0); }\n";
        let inputs = EffectInputs::new(
            [1.5, 0.0, -3.0, 9.0, 0.0, 0.0, 0.0, 2.0e9],
            [1, 1, 1, 0, 0, 0, 0, 1],
        );
        let m = marked(text, &inputs);
        assert!(
            m.starts_with(text) && m.lines().count() == text.lines().count() + 2,
            "{m}"
        );
        let (back, read) = split(&m);
        assert_eq!(back, text);
        assert_eq!(
            read,
            Some(EffectInputs {
                numeric: [1.5, 0.0, -3.0, 0.0, 0.0, 0.0, 0.0, 2.0e9],
                present: [1, 1, 1, 0, 0, 0, 0, 1]
            })
        );
        let other = marked(text, &EffectInputs::new([7.0; 8], [1; 8]));
        assert_eq!(split(&other).0, split(&m).0);
        let volume = format!("{m}\n// lince:volume steps=32");
        let (back, read) = split(&volume);
        assert_eq!(back, format!("{text}\n// lince:volume steps=32"));
        assert!(read.is_some());
    }

    #[test]
    fn a_line_that_does_not_read_is_left_in_the_text() {
        let plain = "fn shade() {}";
        assert_eq!(split(plain), (Cow::Borrowed(plain), None));
        for bad in [
            "x\n// lince:inputs ",
            "x\n// lince:inputs 3f800000 01",
            "x\n// lince:inputs 3f800000 0 0 0 0 0 0 0 01",
            "x\n// lince:inputs 00000000 00000000 00000000 00000000 00000000 00000000 00000000 00000000 01 02",
            "x\n// lince:inputs 0000000g 00000000 00000000 00000000 00000000 00000000 00000000 00000000 01",
        ] {
            assert_eq!(split(bad), (Cow::Borrowed(bad), None), "{bad}");
        }
    }

    #[test]
    fn a_value_that_is_no_number_reads_as_zero_and_a_flag_as_one_bit() {
        let i = EffectInputs::new(
            [f32::NAN, f32::INFINITY, 4.0, 5.0, 0.0, 0.0, 0.0, 0.0],
            [1, 7, 0, 1, 0, 0, 0, 0],
        );
        assert_eq!(i.numeric[..4], [0.0, 0.0, 0.0, 5.0]);
        assert_eq!(i.present[..4], [1, 1, 0, 1]);
        assert!(!i.is_empty() && EffectInputs::default().is_empty());
        let (_, read) = split(
            "x\n// lince:inputs 7fc00000 00000000 00000000 00000000 00000000 00000000 00000000 00000000 01",
        );
        assert_eq!(read.map(|r| (r.numeric[0], r.present[0])), Some((0.0, 1)));
    }
}
