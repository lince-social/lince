use std::borrow::Cow;

pub const SLOTS: usize = 8;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EffectInputs {
    pub numeric: [f32; SLOTS],
    pub present: [u32; SLOTS],
}

impl EffectInputs {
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

    pub fn is_empty(&self) -> bool {
        self.present.iter().all(|p| *p == 0)
    }
}

pub fn enabled() -> bool {
    crate::unvalidated::allows(crate::unvalidated::path::EFFECT_INPUTS)
}

const MARK: &str = "\n// lince:inputs ";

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
