//! Synchronous in-process processor contract. Large values exist only inside
//! this call. An implementation gets no presentation or acquisition handles.
use super::pipeline::Spec;
use nucleus::geist::stream::Interval;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::ops::Range;

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Instruction {
    #[default]
    Mirror,
    Copy,
    /// Structured instructions for another registered processor. This is
    /// operator-authored configuration and never a captured transcript.
    Text(String),
}

impl Instruction {
    pub fn text(&self) -> &str {
        match self {
            Self::Mirror => "mirror",
            Self::Copy => "copy",
            Self::Text(value) => value,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Patch {
    #[default]
    Amber,
    Blue,
}

/// Immutable, pinned image. Imported photos can be passed here after the
/// source grants and decoded layout have been checked by their owner.
pub struct Photo {
    revision: String,
    size: [u32; 2],
    pixels: Box<[u8]>,
}

impl Photo {
    pub fn new(revision: String, size: [u32; 2], rgba: Box<[u8]>) -> Result<Self, String> {
        if revision.is_empty() || revision.len() > 128 || revision.contains(char::is_control)
            || size.iter().any(|n| !(1..=1024).contains(n))
            || rgba.len() != size[0] as usize * size[1] as usize * 4
        {
            return Err("Invalid or over-budget reference photo".into());
        }
        Ok(Self { revision, size, pixels: rgba })
    }

    pub fn revision(&self) -> &str { &self.revision }
    pub fn size(&self) -> [u32; 2] { self.size }
    pub fn rgba(&self) -> &[u8] { &self.pixels }
}

impl Patch {
    pub fn photo(self) -> Photo {
        let (name, colour) = match self {
            Self::Amber => ("amber-v1", [255, 180, 0, 255]),
            Self::Blue => ("blue-v1", [0, 40, 255, 255]),
        };
        Photo { revision: name.into(), size: [2, 2], pixels: colour.repeat(4).into_boxed_slice() }
    }
}

pub struct Inputs<'a> {
    pub generation: u64,
    pub index: u32,
    pub interval: Interval,
    pub samples: Range<u64>,
    pub size: [u32; 2],
    pub photo: &'a Photo,
    pub instruction: &'a str,
    pub rgba: &'a [u8],
    pub stereo_i16_le: &'a [u8],
}

/// The explicit output adapter is selected when the session is opened.
/// Both the declared field names and the delivered unit must match.
#[derive(Serialize,Deserialize)]
#[serde(tag="kind",rename_all="kebab-case",deny_unknown_fields)]
pub enum Reply {
    Frame { index: u32, caption: String, score: f64 },
    Percent { one_based: u32, label: String, confidence_percent: f64 },
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Adapter {
    #[default]
    Reference,
    Percent,
}

impl Adapter {
    pub(super) fn decode(self, index: u32, result: Reply) -> Result<(String, f64), String> {
        let (key, caption, score) = match (self, result) {
            (Self::Reference, Reply::Frame { index, caption, score }) => (index, caption, score),
            (Self::Percent, Reply::Percent { one_based, label, confidence_percent }) =>
                (one_based.checked_sub(1).ok_or("Invalid frame ordinal")?, label, confidence_percent / 100.0),
            _ => return Err("Missing output adapter".into()),
        };
        if index != key || !(0.0..=1.0).contains(&score) || caption.len() > 256
            || caption.contains(char::is_control)
        {
            return Err("Uncorrelated or invalid media result".into());
        }
        Ok((caption, score))
    }
}

pub trait Processor: Send {
    fn process(&mut self, sample: Inputs<'_>, video: &mut [u8], audio: &mut [u8])
        -> Result<Reply, String>;
}

pub struct Reference;
pub struct Percent;

pub(super) fn built_in(spec: &Spec) -> Box<dyn Processor> {
    match spec.processor {
        Adapter::Reference => Box::new(Reference),
        Adapter::Percent => Box::new(Percent),
    }
}

fn transform(input: &Inputs<'_>, video: &mut [u8], audio: &mut [u8]) -> Result<f64, String> {
    let [width, height] = input.size.map(|v| v as usize);
    let [pw, ph] = input.photo.size.map(|v| v as usize);
    if width == 0 || height == 0 || pw > width || ph > height
        || width.checked_mul(height).and_then(|n| n.checked_mul(4)) != Some(video.len())
        || input.rgba.len() != video.len() || audio.len() != input.stereo_i16_le.len()
        || audio.len() % 4 != 0
    {
        return Err("Incompatible media ports".into());
    }
    let stride = width * 4;
    match input.instruction {
        "mirror" => {
            for (src, dst) in input.rgba.chunks_exact(stride).zip(video.chunks_exact_mut(stride)) {
                for (from, to) in src.rchunks_exact(4).zip(dst.chunks_exact_mut(4)) {
                    to.copy_from_slice(from);
                }
            }
        }
        "copy" => video.copy_from_slice(input.rgba),
        _ => return Err("Unknown image instruction".into()),
    }
    for (src, dst) in input.photo.pixels.chunks_exact(pw * 4).zip(video.chunks_exact_mut(stride)) {
        dst[..pw * 4].copy_from_slice(src);
    }
    let mut peak = 0u16;
    for (src, dst) in input.stereo_i16_le.chunks_exact(2).zip(audio.chunks_exact_mut(2)) {
        let value = i16::from_le_bytes([src[0], src[1]]);
        peak = peak.max(value.unsigned_abs());
        dst.copy_from_slice(&(value / 2).to_le_bytes());
    }
    Ok((f64::from(peak) / f64::from(i16::MAX)).min(1.0))
}

impl Processor for Reference {
    fn process(&mut self, sample: Inputs<'_>, video: &mut [u8], audio: &mut [u8])
        -> Result<Reply, String>
    {
        Ok(Reply::Frame {
            score: transform(&sample, video, audio)?,
            caption: sample.index.to_string(),
            index: sample.index,
        })
    }
}

impl Processor for Percent {
    fn process(&mut self, sample: Inputs<'_>, video: &mut [u8], audio: &mut [u8])
        -> Result<Reply, String>
    {
        Ok(Reply::Percent {
            confidence_percent: transform(&sample, video, audio)? * 100.0,
            label: sample.index.to_string(),
            one_based: sample.index.checked_add(1).ok_or("Frame ordinal exhausted")?,
        })
    }
}

pub(super) fn pattern(index: u32, width: u32, out: &mut [u8]) {
    for (row, line) in out.chunks_exact_mut(width as usize * 4).enumerate() {
        for (column, pixel) in line.chunks_exact_mut(4).enumerate() {
            pixel.copy_from_slice(&[column as u8, row as u8, index as u8, 255]);
        }
    }
    // The input itself carries the full frame number. After mirroring the
    // marker is at the opposite edge, separate from the output photo.
    let [a, b, c, _] = index.to_le_bytes();
    out[..4].copy_from_slice(&[a, b, c, 255]);
}

pub(super) fn pulse(index: u32, out: &mut [u8]) {
    let sample: i16 = if matches!(index, 30 | 150 | 270 | 390 | 510) { i16::MAX } else { 64 };
    for pair in out.chunks_exact_mut(4) {
        pair[..2].copy_from_slice(&sample.to_le_bytes());
        pair[2..].copy_from_slice(&(-sample).to_le_bytes());
    }
}
