//! Compare an elaborated pixel design, including every internal signal at
//! each stimulus. Functional stimulus time is independent of target timing.
use super::*;
use crate::hdl::{PIXEL_PAIRS, saturating_reference};

pub const START: &str = r#"`timescale 1ns/1ps
module correct_pixel(input wire [7:0] pixel, bias,
                     output wire [7:0] result);
  wire [8:0] total;
  assign total = {1'b0, pixel} + {1'b0, bias};
  assign result = total[8] ? 8'hff : total[7:0];
endmodule
"#;
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Vector {
    pub ns: u64,
    pub pixel: u8,
    pub bias: u8,
}
impl Vector {
    pub fn exhaustive() -> Vec<Self> {
        (0..PIXEL_PAIRS)
            .map(|k| Self {
                ns: u64::from(k),
                pixel: (k >> 8) as u8,
                bias: k as u8,
            })
            .collect()
    }
    pub fn expected(&self) -> u8 {
        saturating_reference(self.pixel, self.bias)
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Mismatch {
    pub index: usize,
    pub ns: u64,
    pub pixel: u8,
    pub bias: u8,
    pub expected: u8,
    pub observed: String,
    pub signal: String,
    pub line: usize,
}
impl Mismatch {
    pub fn describe(&self) -> String {
        format!(
            "Vector {} · {} ns · {} + {} · expected {} · observed {} on {} at line {}",
            self.index,
            self.ns,
            self.pixel,
            self.bias,
            self.expected,
            self.observed,
            self.signal,
            self.line
        )
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Track {
    pub signal: Signal,
    /// Fixed-width columns. One bit per ASCII byte, including x and z.
    pub values: String,
}
impl Track {
    pub fn sample(&self, index: usize) -> Option<&str> {
        let n = usize::from(self.signal.width);
        let start = index.checked_mul(n)?;
        self.values.get(start..start.checked_add(n)?)
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Report {
    pub first: Option<Mismatch>,
    pub failed: usize,
    pub vectors: Vec<Vector>,
    pub tracks: Vec<Track>,
    pub depth: usize,
}
impl Report {
    pub fn track(&self, name: &str) -> Result<&Track, String> {
        self.tracks
            .iter()
            .find(|t| t.signal.name == name)
            .ok_or_else(|| format!("No waveform for {name}."))
    }
    pub fn window(&self, query: &str) -> Result<String, String> {
        let times = self.vectors.iter().map(|v| v.ns).collect::<Vec<_>>();
        let (mut lines, range) = window(
            &self.tracks,
            &times,
            self.first.as_ref().map_or(0, |m| m.index),
            query,
        )?;
        let slice = &self.vectors[range];
        lines.push(format!(
            "Rust hex · {}",
            slice
                .iter()
                .map(|v| format!("{:02x}", v.expected()))
                .collect::<Vec<_>>()
                .join(" │ ")
        ));
        Ok(lines.join("\n"))
    }
}
pub(super) fn window(
    tracks: &[Track],
    times: &[u64],
    cursor: usize,
    query: &str,
) -> Result<(Vec<String>, std::ops::Range<usize>), String> {
    let mut parts = query.split_whitespace();
    let select = parts.next().unwrap_or("all");
    let line = select
        .strip_prefix("line=")
        .map(str::parse::<usize>)
        .transpose()
        .map_err(|_| "Give a source line.")?;
    let index = match parts.next() {
        None => cursor,
        Some(t) => {
            let time = t
                .parse::<u64>()
                .map_err(|_| "Enter an elapsed time in ns.")?;
            times
                .partition_point(|v| *v <= time)
                .checked_sub(1)
                .ok_or("Time precedes this trace.")?
        }
    };
    if times.is_empty() || index >= times.len() {
        return Err("Choose a time inside the waveform.".into());
    }
    let start = index.saturating_sub(3);
    let until = (index + 6).min(times.len());
    let slice = &times[start..until];
    let mut lines = vec![format!(
        "Time ns · {}",
        slice
            .iter()
            .map(|v| v.to_string())
            .collect::<Vec<_>>()
            .join(" │ ")
    )];
    for t in tracks {
        let s = &t.signal;
        if select != "all"
            && s.name != select
            && line.is_none_or(|l| s.operation != Some(l) && s.declaration != l)
        {
            continue;
        }
        let mut cells = Vec::new();
        for i in start..until {
            let bits = t.sample(i).ok_or("Incomplete waveform.")?;
            let value = match u64::from_str_radix(bits, 2) {
                Ok(v) if s.width == 1 => {
                    if v == 0 {
                        "▁▁".to_string()
                    } else {
                        "▔▔".to_string()
                    }
                }
                Ok(v) => format!("{v:x}"),
                Err(_) => bits.to_string(),
            };
            cells.push(if i == index {
                format!("[{value}]")
            } else {
                value
            });
        }
        lines.push(format!(
            "{} · L{} · {}",
            s.name,
            s.operation.unwrap_or(s.declaration),
            cells.join(" │ ")
        ));
    }
    if lines.len() == 1 {
        return Err("Choose all, an exact port or internal signal, or line=N.".into());
    }
    Ok((lines, start..until))
}
pub fn compare(
    mut d: Design,
    ports: [&str; 3],
    vectors: Vec<Vector>,
    tolerance: u8,
) -> Result<Report, String> {
    use Direction::*;
    if !d.processes.is_empty() {
        return Err("Use the clock study to exercise a sequential design.".into());
    }
    let [pixel, bias, result] = ports;
    if vectors.is_empty()
        || vectors.len() > 100_000
        || vectors.windows(2).any(|w| w[0].ns >= w[1].ns)
    {
        return Err("Use 1 to 100000 distinct increasing stimulus times.".into());
    }
    if pixel == bias || d.ports().count() != 3 {
        return Err("Choose two distinct input buses and one output.".into());
    }
    for (name, dir) in [(pixel, Input), (bias, Input), (result, Output)] {
        let sig = &d.signals[d.id(name)?];
        if sig.width != 8 || sig.direction != Some(dir) {
            return Err(format!(
                "{} must be an unsigned eight-bit {dir:?}.",
                sig.name
            ));
        }
    }
    let out = d.id(result)?;
    let bits = d
        .signals
        .iter()
        .map(|s| usize::from(s.width))
        .sum::<usize>();
    if bits * vectors.len() > 20 * 1024 * 1024 || d.signals.len() * vectors.len() > 3_000_000 {
        return Err("Use a smaller measured tile for this design.".into());
    }
    let mut depth = vec![0; d.signals.len()];
    for &id in &d.order {
        let mut inputs = BTreeSet::new();
        d.continuous[&id].reads(&mut inputs);
        depth[id] = 1 + inputs.iter().map(|&n| depth[n]).max().unwrap_or(0);
    }
    let mut r = Report {
        vectors,
        failed: 0,
        first: None,
        depth: depth[out],
        tracks: d
            .signals
            .iter()
            .map(|s| Track {
                signal: s.clone(),
                values: String::new(),
            })
            .collect(),
    };
    for (index, v) in r.vectors.iter().enumerate() {
        d.drive(pixel, Word::unsigned(8, v.pixel.into()))?;
        d.drive(bias, Word::unsigned(8, v.bias.into()))?;
        d.settle();
        for (track, value) in r.tracks.iter_mut().zip(&d.values) {
            track.values.push_str(&value.text())
        }
        let value = d.values[out];
        let expected = v.expected();
        if value
            .number()
            .is_none_or(|actual| (actual as u8).abs_diff(expected) > tolerance)
        {
            r.failed += 1;
            r.first.get_or_insert_with(|| Mismatch {
                index,
                ns: v.ns,
                pixel: v.pixel,
                bias: v.bias,
                expected,
                observed: value.text(),
                signal: result.into(),
                line: d.signals[out]
                    .operation
                    .unwrap_or(d.signals[out].declaration),
            });
        }
    }
    Ok(r)
}
