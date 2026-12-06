//! The system's audio devices, through `cpal` (the `device` feature; MD-21). Never opened by a
//! test or a measurement: those use [`super::device::Null`].
//!
//! An output is asked for the mixer's own format (stereo `f32` at 48 kHz) where the device
//! offers it; otherwise the device's default is taken and the mix is converted on the way out:
//! channels mapped (one: the two mixed; more than two: the first two), the rate changed by linear
//! interpolation, samples converted. An input's channels are mixed into one at the device's rate.
//! Both conversions run in the device's callback on memory made when the stream opened.

use super::device::{Backend, CaptureFn, FailFn, RenderFn, Stream};
use super::mixer::AudioError;
use super::{CHANNELS, RATE, sane};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use lince_wire::time::{Ns, now_ns};

/// Mixed frames asked for at a time while converting.
const BLOCK: usize = 512;
/// Devices listed in a chooser at most.
const LISTED: usize = 32;

/// The system's audio devices.
#[derive(Clone, Copy, Debug, Default)]
pub struct System;

/// An open `cpal` stream.
struct Open {
    /// Kept for its life: dropped, the stream closes.
    _stream: cpal::Stream,
    rate: u32,
    name: String,
}

impl Stream for Open {
    fn rate(&self) -> u32 {
        self.rate
    }

    fn name(&self) -> &str {
        &self.name
    }
}

fn device_error(e: impl std::fmt::Display) -> AudioError {
    AudioError::Device(e.to_string())
}

fn named(device: &cpal::Device) -> Option<String> {
    device.description().ok().map(|d| d.name().to_owned())
}

/// The buffer asked of a device: about 10 ms where it says what it takes, else its default.
fn stream_config(supported: &cpal::SupportedStreamConfig) -> cpal::StreamConfig {
    let mut config = supported.config();
    if let cpal::SupportedBufferSize::Range { min, max } = supported.buffer_size()
        && *min > 0
        && min <= max
    {
        config.buffer_size = cpal::BufferSize::Fixed(512_u32.clamp(*min, *max));
    }
    config
}

/// The output format to ask of `device`: the mixer's own where it is offered, else the
/// device's default.
fn output_format(device: &cpal::Device) -> Result<cpal::SupportedStreamConfig, AudioError> {
    if let Ok(ranges) = device.supported_output_configs() {
        let stereo: Vec<_> = ranges
            .filter(|r| usize::from(r.channels()) == CHANNELS && r.contains_rate(RATE))
            .collect();
        if let Some(range) = stereo
            .iter()
            .find(|r| r.sample_format() == cpal::SampleFormat::F32)
            .or(stereo.first())
        {
            return Ok(range.with_sample_rate(RATE));
        }
    }
    device.default_output_config().map_err(device_error)
}

/// The mix on its way to a device of another shape.
struct Feed {
    render: RenderFn,
    /// The device's channels and rate.
    channels: usize,
    rate: u32,
    /// Mixed frames a device frame.
    step: f64,
    /// Mixed frames, interleaved stereo: the last frame of the block before, then a block.
    block: Vec<f32>,
    /// Frames valid in `block`.
    len: usize,
    /// Where the next device frame reads, in frames of `block`.
    at: f64,
}

impl Feed {
    fn new(render: RenderFn, channels: usize, rate: u32) -> Feed {
        Feed {
            render,
            channels,
            rate,
            step: f64::from(RATE) / f64::from(rate),
            block: vec![0.0; (BLOCK + 1) * CHANNELS],
            len: 0,
            at: 0.0,
        }
    }

    /// Fills a device buffer; `sounds_at`: when its first frame is heard.
    fn fill<T>(&mut self, data: &mut [T], sounds_at: Ns)
    where
        T: cpal::SizedSample + cpal::FromSample<f32>,
    {
        let channels = self.channels;
        let later = |frames: usize, rate: u32| {
            sounds_at + frames as u64 * 1_000_000_000 / u64::from(rate.max(1))
        };
        if self.rate == RATE {
            let mut done = 0;
            for part in data.chunks_mut(BLOCK * channels) {
                let frames = part.len() / channels;
                (self.render)(&mut self.block[..frames * CHANNELS], later(done, self.rate));
                for (out, mixed) in part
                    .chunks_exact_mut(channels)
                    .zip(self.block.as_chunks::<CHANNELS>().0)
                {
                    put(out, mixed[0], mixed[1]);
                }
                done += frames;
            }
            return;
        }
        for (done, out) in data.chunks_exact_mut(channels).enumerate() {
            while self.at as usize + 1 >= self.len {
                let last = self.len.saturating_sub(1);
                if self.len == 0 {
                    self.block[..CHANNELS].fill(0.0);
                } else {
                    self.block
                        .copy_within(last * CHANNELS..(last + 1) * CHANNELS, 0);
                }
                (self.render)(&mut self.block[CHANNELS..], later(done, self.rate));
                self.at -= last as f64;
                self.len = BLOCK + 1;
            }
            let i = self.at as usize;
            let f = (self.at - i as f64) as f32;
            let (a, b) = (
                &self.block[i * CHANNELS..(i + 1) * CHANNELS],
                &self.block[(i + 1) * CHANNELS..(i + 2) * CHANNELS],
            );
            put(out, a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f);
            self.at += self.step;
        }
    }
}

/// One mixed frame into one device frame: one channel takes both mixed, more than two take the
/// first two.
fn put<T>(out: &mut [T], left: f32, right: f32)
where
    T: cpal::SizedSample + cpal::FromSample<f32>,
{
    match out {
        [only] => *only = T::from_sample(sane((left + right) * 0.5)),
        [l, r, rest @ ..] => {
            *l = T::from_sample(sane(left));
            *r = T::from_sample(sane(right));
            rest.fill(T::from_sample(0.0));
        }
        [] => {}
    }
}

fn output_stream<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    mut feed: Feed,
    mut failed: FailFn,
) -> Result<cpal::Stream, AudioError>
where
    T: cpal::SizedSample + cpal::FromSample<f32>,
{
    device
        .build_output_stream(
            config,
            move |data: &mut [T], info: &cpal::OutputCallbackInfo| {
                let stamp = info.timestamp();
                let ahead = stamp
                    .playback
                    .checked_duration_since(stamp.callback)
                    .map_or(0, |d| d.as_nanos() as Ns);
                feed.fill(data, now_ns().saturating_add(ahead));
            },
            move |e| failed(e.to_string()),
            None,
        )
        .map_err(device_error)
}

fn input_stream<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    mut capture: CaptureFn,
    mut failed: FailFn,
) -> Result<cpal::Stream, AudioError>
where
    T: cpal::SizedSample,
    f32: cpal::FromSample<T>,
{
    let channels = usize::from(config.channels).max(1);
    let mut mono = vec![0.0f32; BLOCK * 8];
    device
        .build_input_stream(
            config,
            move |data: &[T], _: &cpal::InputCallbackInfo| {
                for part in data.chunks(mono.len() * channels) {
                    let frames = part.len() / channels;
                    for (to, frame) in mono.iter_mut().zip(part.chunks_exact(channels)) {
                        *to = sane(
                            frame
                                .iter()
                                .map(|s| <f32 as cpal::Sample>::from_sample(*s))
                                .sum::<f32>()
                                / channels as f32,
                        );
                    }
                    capture(&mono[..frames]);
                }
            },
            move |e| failed(e.to_string()),
            None,
        )
        .map_err(device_error)
}

/// Builds a stream for whatever sample type the device takes.
macro_rules! for_format {
    ($format:expr, $build:ident, $($args:expr),+) => {
        match $format {
            cpal::SampleFormat::F32 => $build::<f32>($($args),+),
            cpal::SampleFormat::F64 => $build::<f64>($($args),+),
            cpal::SampleFormat::I8 => $build::<i8>($($args),+),
            cpal::SampleFormat::I16 => $build::<i16>($($args),+),
            cpal::SampleFormat::I24 => $build::<cpal::I24>($($args),+),
            cpal::SampleFormat::I32 => $build::<i32>($($args),+),
            cpal::SampleFormat::I64 => $build::<i64>($($args),+),
            cpal::SampleFormat::U8 => $build::<u8>($($args),+),
            cpal::SampleFormat::U16 => $build::<u16>($($args),+),
            cpal::SampleFormat::U24 => $build::<cpal::U24>($($args),+),
            cpal::SampleFormat::U32 => $build::<u32>($($args),+),
            cpal::SampleFormat::U64 => $build::<u64>($($args),+),
            _ => Err(AudioError::Unavailable("Unsupported audio sample format".into())),
        }
    };
}

impl Backend for System {
    fn outputs(&mut self) -> Result<Vec<String>, AudioError> {
        Ok(cpal::default_host()
            .output_devices()
            .map_err(device_error)?
            .filter_map(|d| named(&d))
            .take(LISTED)
            .collect())
    }

    fn inputs(&mut self) -> Result<Vec<String>, AudioError> {
        Ok(cpal::default_host()
            .input_devices()
            .map_err(device_error)?
            .filter_map(|d| named(&d))
            .take(LISTED)
            .collect())
    }

    fn open_output(
        &mut self,
        name: Option<&str>,
        render: RenderFn,
        failed: FailFn,
    ) -> Result<Box<dyn Stream>, AudioError> {
        let host = cpal::default_host();
        let device = match name {
            Some(name) => host
                .output_devices()
                .map_err(device_error)?
                .find(|d| named(d).as_deref() == Some(name))
                .ok_or_else(|| {
                    AudioError::Unavailable("The selected speaker is unavailable.".into())
                })?,
            None => host
                .default_output_device()
                .ok_or_else(|| AudioError::Unavailable("No sound output available".into()))?,
        };
        let supported = output_format(&device)?;
        let config = stream_config(&supported);
        let (channels, rate) = (usize::from(config.channels), config.sample_rate);
        if channels == 0 || channels > 8 || !(8_000..=192_000).contains(&rate) {
            return Err(AudioError::Unavailable(
                "Choose a supported audio output".into(),
            ));
        }
        let feed = Feed::new(render, channels, rate);
        let stream = for_format!(
            supported.sample_format(),
            output_stream,
            &device,
            config,
            feed,
            failed
        )?;
        stream.play().map_err(device_error)?;
        Ok(Box::new(Open {
            _stream: stream,
            rate,
            name: named(&device).unwrap_or_else(|| "Audio output".into()),
        }))
    }

    fn open_input(
        &mut self,
        name: Option<&str>,
        capture: CaptureFn,
        failed: FailFn,
    ) -> Result<Box<dyn Stream>, AudioError> {
        let host = cpal::default_host();
        let device = match name {
            Some(name) => host
                .input_devices()
                .map_err(device_error)?
                .find(|d| named(d).as_deref() == Some(name))
                .ok_or_else(|| {
                    AudioError::Unavailable("The selected microphone is unavailable.".into())
                })?,
            None => host
                .default_input_device()
                .ok_or_else(|| AudioError::Unavailable("No microphone available".into()))?,
        };
        let supported = device.default_input_config().map_err(device_error)?;
        let config = stream_config(&supported);
        let rate = config.sample_rate;
        if config.channels == 0 || config.channels > 8 || !(8_000..=192_000).contains(&rate) {
            return Err(AudioError::Unavailable(
                "Unsupported microphone format".into(),
            ));
        }
        let stream = for_format!(
            supported.sample_format(),
            input_stream,
            &device,
            config,
            capture,
            failed
        )?;
        stream.play().map_err(device_error)?;
        Ok(Box::new(Open {
            _stream: stream,
            rate,
            name: named(&device).unwrap_or_else(|| "Microphone".into()),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A feed whose mix counts its frames: frame n is (n, −n) scaled, so the output shows which
    /// mixed frames it was made from. No device is opened.
    fn counting(channels: usize, rate: u32) -> Feed {
        counting_by(channels, rate, 1_000.0)
    }

    /// A mix whose frame `n` is `n / per` on the left and its negative on the right.
    fn counting_by(channels: usize, rate: u32, per: f32) -> Feed {
        let mut n = 0.0f32;
        Feed::new(
            Box::new(move |out, _| {
                for frame in out.as_chunks_mut::<CHANNELS>().0 {
                    frame[0] = n / per;
                    frame[1] = -n / per;
                    n += 1.0;
                }
            }),
            channels,
            rate,
        )
    }

    #[test]
    fn at_the_mixers_rate_the_mix_goes_straight_through_and_channels_are_mapped() {
        let mut stereo = counting(2, RATE);
        let mut out = vec![0.0f32; 6];
        stereo.fill(&mut out, 0);
        assert_eq!(out, vec![0.0, 0.0, 0.001, -0.001, 0.002, -0.002]);
        let mut one = counting(1, RATE);
        let mut out = vec![1.0f32; 3];
        one.fill(&mut out, 0);
        assert_eq!(out, vec![0.0; 3]);
        let mut four = counting(4, RATE);
        let mut out = vec![1.0f32; 8];
        four.fill(&mut out, 0);
        assert_eq!(out, vec![0.0, 0.0, 0.0, 0.0, 0.001, -0.001, 0.0, 0.0]);
        let mut long = counting(2, RATE);
        let mut out = vec![0.0f32; (BLOCK + 3) * 2];
        long.fill(&mut out, 0);
        assert!((out[(BLOCK + 2) * 2] - (BLOCK + 2) as f32 / 1_000.0).abs() < 1e-6);
    }

    #[test]
    fn at_another_rate_the_mix_is_interpolated_without_a_break_between_buffers() {
        let mut half = counting(2, RATE / 2);
        let mut out = vec![0.0f32; 8];
        half.fill(&mut out, 0);
        let lefts: Vec<f32> = out.as_chunks::<2>().0.iter().map(|f| f[0]).collect();
        assert_eq!(lefts, vec![0.0, 0.001, 0.003, 0.005]);
        half.fill(&mut out, 0);
        assert!((out[0] - 0.007).abs() < 1e-6, "{out:?}");
        let mut double = counting(2, RATE * 2);
        let mut out = vec![0.0f32; 12];
        double.fill(&mut out, 0);
        let lefts: Vec<f32> = out.as_chunks::<2>().0.iter().map(|f| f[0]).collect();
        assert!(
            lefts
                .iter()
                .zip([0.0, 0.0, 0.0, 0.0005, 0.001, 0.0015])
                .all(|(a, b)| (a - b).abs() < 1e-6),
            "{lefts:?}"
        );
        // A second of counting at 1/1000 per frame reaches 48, which the device output holds to
        // full scale (`sane`); counted at 1/100,000 it stays inside it.
        let mut odd = counting_by(2, 44_100, 100_000.0);
        let mut out = vec![0.0f32; 44_100 * 2];
        odd.fill(&mut out, 0);
        let last = out[44_099 * 2];
        assert!(
            (last - 0.47998).abs() < 0.0001,
            "{last}: one second of a 44.1 kHz device takes 48,000 mixed frames"
        );
    }
}
