use serde::{Deserialize, Serialize};
const SVG: &[u8] = include_bytes!("../../../../institute/assets/characters/fiote/fiote-seated.svg");

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Ord, PartialOrd, Serialize, Deserialize)]
pub struct Palette {
    pub fur: [u8; 4],
    pub light: [u8; 4],
    pub accent: [u8; 4],
}

impl Default for Palette {
    fn default() -> Self {
        Self {
            fur: [18, 18, 20, 255],
            light: [248, 250, 252, 255],
            accent: [99, 102, 241, 255],
        }
    }
}

impl Palette {
    pub fn svg(self) -> String {
        let mapping = [
            ("#bbc1c2", mix(self.fur, self.light, 0.08)),
            ("#737e86", self.fur),
            ("#7e8990", mix(self.fur, self.light, 0.12)),
            ("#849097", self.fur),
            ("#35434d", mix(self.light, self.fur, 0.25)),
            ("#26333e", mix(self.light, self.fur, 0.35)),
            ("#cbb3aa", mix(self.light, self.fur, 0.30)),
            ("#dddcd0", mix(self.light, self.fur, 0.12)),
            ("#faf0db", self.light),
            ("#f5eddb", self.light),
            ("#d4cebf", mix(self.light, self.fur, 0.15)),
            ("#d7dbd6", mix(self.light, self.fur, 0.15)),
            ("#748087", mix(self.light, self.fur, 0.45)),
            ("#59656b", mix(self.light, self.fur, 0.45)),
            ("#536168", mix(self.light, self.fur, 0.45)),
            ("#758087", mix(self.light, self.fur, 0.45)),
            ("#cbd59c", mix(self.light, self.fur, 0.12)),
            ("#4b3e40", mix(self.light, self.fur, 0.70)),
            ("#fff", self.light),
        ];
        let mut svg = String::from_utf8(SVG.to_vec()).expect("packaged Fiote SVG");
        for (index, (original, _)) in mapping.iter().enumerate() {
            svg = svg.replace(original, &format!("FIOTE_COLOR_{index}_"));
        }
        for (index, (_, value)) in mapping.iter().enumerate() {
            svg = svg.replace(
                &format!("FIOTE_COLOR_{index}_"),
                &format!(
                    "#{:02x}{:02x}{:02x}{:02x}",
                    value[0], value[1], value[2], value[3]
                ),
            );
        }
        svg = svg.replace(
            "<defs>",
            &format!(
                "<style>.fiote-pupil{{fill:#{:02x}{:02x}{:02x}{:02x}}}</style><defs>",
                self.fur[0], self.fur[1], self.fur[2], self.fur[3]
            ),
        );
        svg
    }
}

pub(super) fn mix(first: [u8; 4], second: [u8; 4], amount: f32) -> [u8; 4] {
    std::array::from_fn(|index| {
        (f32::from(first[index]) * (1.0 - amount) + f32::from(second[index]) * amount).round() as u8
    })
}
