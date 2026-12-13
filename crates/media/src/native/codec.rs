// non-lean-yet

use std::ptr::NonNull;

use rav1d::{
    include::dav1d::{
        data::Dav1dData,
        dav1d::{Dav1dContext, Dav1dSettings},
        headers::DAV1D_PIXEL_LAYOUT_I420,
        picture::Dav1dPicture,
    },
    src::lib::{
        dav1d_close, dav1d_data_create, dav1d_data_unref, dav1d_default_settings,
        dav1d_get_picture, dav1d_open, dav1d_picture_unref, dav1d_send_data,
    },
};
use rav1e::prelude::*;

use super::error;
use crate::{MediaError, Result, video::VideoFrame};

pub const MAX_PACKET: usize = 1_048_576;

pub struct EncodedFrame {
    pub data: Vec<u8>,
    pub keyframe: bool,
}

pub struct VideoEncoder {
    context: Context<u8>,
    width: usize,
    height: usize,
}

impl VideoEncoder {
    pub fn new(width: usize, height: usize, bitrate: i32) -> Result<Self> {
        let mut encoder = EncoderConfig::with_speed_preset(10);
        encoder.width = width;
        encoder.height = height;
        encoder.low_latency = true;
        encoder.time_base = Rational::new(1, 10);
        encoder.min_key_frame_interval = 0;
        encoder.max_key_frame_interval = 20;
        encoder.bitrate = bitrate;
        // rav1e emits quantizer indices starting at 1. With the default zero floor its
        // rate model can underflow on a long run of small, easily compressed frames.
        encoder.min_quantizer = 1;
        encoder.quantizer = 110;
        encoder.speed_settings.rdo_lookahead_frames = 1;
        let context = Config::new()
            .with_encoder_config(encoder)
            .with_threads(1)
            .new_context()
            .map_err(error)?;
        Ok(Self {
            context,
            width,
            height,
        })
    }

    pub fn dimensions(&self) -> (usize, usize) {
        (self.width, self.height)
    }

    pub fn encode(&mut self, input: &VideoFrame, keyframe: bool) -> Result<Option<EncodedFrame>> {
        let mut frame = self.context.new_frame();
        // rav1e pads each plane above and to the left, with different origins
        // for luma and chroma. Keep the padded stride between visible rows.
        let [y_stride, u_stride, v_stride] = frame.planes.each_ref().map(|p| p.cfg.stride);
        let [y_plane, u_plane, v_plane] = frame.planes.each_mut().map(|p| p.data_origin_mut());
        for y in 0..self.height {
            for x in 0..self.width {
                let offset = ((y * input.height as usize / self.height) * input.width as usize
                    + x * input.width as usize / self.width)
                    * 4;
                let r = input.rgba[offset] as i32;
                let g = input.rgba[offset + 1] as i32;
                let b = input.rgba[offset + 2] as i32;
                y_plane[y * y_stride + x] =
                    ((66 * r + 129 * g + 25 * b + 128) / 256 + 16).clamp(0, 255) as u8;
                if x % 2 == 0 && y % 2 == 0 {
                    u_plane[(y / 2) * u_stride + x / 2] =
                        ((-38 * r - 74 * g + 112 * b + 128) / 256 + 128).clamp(0, 255) as u8;
                    v_plane[(y / 2) * v_stride + x / 2] =
                        ((112 * r - 94 * g - 18 * b + 128) / 256 + 128).clamp(0, 255) as u8;
                }
            }
        }
        let params = FrameParameters {
            frame_type_override: if keyframe {
                FrameTypeOverride::Key
            } else {
                FrameTypeOverride::No
            },
            ..Default::default()
        };
        self.context.send_frame((frame, params)).map_err(error)?;
        loop {
            match self.context.receive_packet() {
                // The encoder has lookahead. A forced keyframe may be emitted several
                // calls after the request, so use the type of the actual output.
                Ok(packet) if packet.data.len() <= MAX_PACKET => {
                    return Ok(Some(EncodedFrame {
                        data: packet.data,
                        keyframe: packet.frame_type == FrameType::KEY,
                    }));
                }
                Ok(_) => return Err(MediaError("Encoded video exceeded the frame limit".into())),
                Err(EncoderStatus::Encoded) => continue,
                Err(EncoderStatus::NeedMoreData) => return Ok(None),
                Err(err) => return Err(error(err)),
            }
        }
    }
}

pub struct VideoDecoder(Option<Dav1dContext>);

impl VideoDecoder {
    pub fn new() -> Result<Self> {
        let mut settings = std::mem::MaybeUninit::<Dav1dSettings>::uninit();
        // SAFETY: `settings` provides aligned, writable storage for one Dav1dSettings.
        unsafe {
            dav1d_default_settings(NonNull::from(&mut settings).cast());
        }
        // SAFETY: dav1d_default_settings initializes the entire settings value.
        let mut settings = unsafe { settings.assume_init() };
        // In rav1d 1.1.0 the synchronous error path can release the frame header
        // twice and abort the process. Frame workers report errors via get_picture.
        settings.n_threads = 2;
        settings.max_frame_delay = 2;
        settings.apply_grain = 0;
        settings.frame_size_limit = 1920 * 1080;
        let mut context = None;
        // SAFETY: Both locals are initialized and exclusively borrowed for this call.
        let result = unsafe {
            dav1d_open(
                Some(NonNull::from(&mut context)),
                Some(NonNull::from(&mut settings)),
            )
        };
        if result.0 < 0 {
            return Err(MediaError("AV1 decoder initialization failed".into()));
        }
        Ok(Self(context))
    }

    pub fn decode(&mut self, packet: &[u8]) -> Result<Option<VideoFrame>> {
        if packet.is_empty() || packet.len() > MAX_PACKET {
            return Err(MediaError("Invalid AV1 frame size".into()));
        }
        let mut data = Dav1dData::default();
        // SAFETY: `data` is valid writable storage for the new packet reference.
        let buffer = unsafe { dav1d_data_create(Some(NonNull::from(&mut data)), packet.len()) };
        if buffer.is_null() {
            return Err(MediaError("AV1 buffer allocation failed".into()));
        }
        // SAFETY: The fresh allocation is disjoint from `packet` and holds `packet.len()` bytes.
        unsafe {
            std::ptr::copy_nonoverlapping(packet.as_ptr(), buffer, packet.len());
        }
        // SAFETY: The decoder is open and `data` holds an initialized, uniquely borrowed packet.
        let sent = unsafe { dav1d_send_data(self.0, Some(NonNull::from(&mut data))) };
        // SAFETY: Sending leaves `data` initialized, clearing its reference if it consumed it.
        unsafe {
            dav1d_data_unref(Some(NonNull::from(&mut data)));
        }
        if sent.0 < 0 {
            return Err(MediaError("Invalid AV1 packet".into()));
        }
        let mut picture = Dav1dPicture::default();
        // SAFETY: The decoder is open and `picture` is writable output storage.
        let mut got = unsafe { dav1d_get_picture(self.0, Some(NonNull::from(&mut picture))) };
        if got.0 == -libc::EAGAIN {
            // Each call packet is a complete temporal unit. Drain the worker now so
            // the last picture of a stationary share never waits for another packet.
            // SAFETY: No picture reference was returned and the decoder is still open.
            got = unsafe { dav1d_get_picture(self.0, Some(NonNull::from(&mut picture))) };
        }
        if got.0 == -libc::EAGAIN {
            return Ok(None);
        }
        if got.0 < 0 {
            return Err(MediaError("AV1 picture decoding failed".into()));
        }
        let result = Self::frame(&picture);
        // SAFETY: The successful get gave us an owned picture reference, and all reads are done.
        unsafe {
            dav1d_picture_unref(Some(NonNull::from(&mut picture)));
        }
        result.map(Some)
    }

    fn frame(picture: &Dav1dPicture) -> Result<VideoFrame> {
        let p = &picture.p;
        if p.w <= 0
            || p.h <= 0
            || p.w > 1920
            || p.h > 1080
            || p.bpc != 8
            || p.layout != DAV1D_PIXEL_LAYOUT_I420
        {
            return Err(MediaError("Unsupported AV1 frame format".into()));
        }
        let width = p.w as usize;
        let height = p.h as usize;
        let mut planes = Vec::with_capacity(3);
        for index in 0..3 {
            let rows = if index == 0 {
                height
            } else {
                height.div_ceil(2)
            };
            let columns = if index == 0 { width } else { width.div_ceil(2) };
            let stride = picture.stride[usize::from(index > 0)];
            if stride < columns as isize || stride > 65536 {
                return Err(MediaError("Invalid decoded video stride".into()));
            }
            let ptr = picture.data[index].ok_or_else(|| MediaError("Missing AV1 plane".into()))?;
            let mut plane = Vec::with_capacity(rows * columns);
            for row in 0..rows {
                // SAFETY: The owned 8-bit I420 picture keeps this plane live until unref.
                // The checked dimensions and stride keep the row within the decoder's plane.
                let row = unsafe {
                    std::slice::from_raw_parts(
                        ptr.as_ptr().cast::<u8>().add(row * stride as usize),
                        columns,
                    )
                };
                plane.extend_from_slice(row);
            }
            planes.push(plane);
        }
        let mut rgba = Vec::with_capacity(width * height * 4);
        for y in 0..height {
            for x in 0..width {
                let l = planes[0][y * width + x] as i32 - 16;
                let c = (y / 2) * width.div_ceil(2) + x / 2;
                let u = planes[1][c] as i32 - 128;
                let v = planes[2][c] as i32 - 128;
                rgba.extend_from_slice(&[
                    ((298 * l + 409 * v + 128) >> 8).clamp(0, 255) as u8,
                    ((298 * l - 100 * u - 208 * v + 128) >> 8).clamp(0, 255) as u8,
                    ((298 * l + 516 * u + 128) >> 8).clamp(0, 255) as u8,
                    255,
                ]);
            }
        }
        VideoFrame::new(width as u32, height as u32, rgba)
    }
}

impl Drop for VideoDecoder {
    fn drop(&mut self) {
        // SAFETY: This is the sole close of the context returned by dav1d_open.
        unsafe {
            dav1d_close(Some(NonNull::from(&mut self.0)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_small_static_screen_share_keeps_encoding_across_keyframes() {
        let frame = VideoFrame::new(160, 90, [20, 230, 30, 255].repeat(160 * 90)).unwrap();
        let mut encoder = VideoEncoder::new(160, 90, 1_000_000).unwrap();
        // Exercise the rate controller after its reservoir fills. The old encoder
        // overflowed after about 40 frames, well after the first decoded picture.
        let mut packets = 0;
        for i in 0..64 {
            if let Some(packet) = encoder.encode(&frame, i == 0).unwrap() {
                assert!(!packet.data.is_empty());
                packets += 1;
            }
        }
        assert!(packets >= 56, "only {packets} packets from 64 frames");
    }

    #[test]
    fn a_late_join_can_display_each_independent_picture_without_a_followup_packet() {
        let mut encoder = VideoEncoder::new(160, 90, 1_000_000).unwrap();
        let mut keys = 0;
        let mut deltas = 0;
        for i in 0..64 {
            let color = if i % 2 == 0 || i < 12 {
                [228, 20, 31, 255]
            } else {
                [20, 31, 228, 255]
            };
            let frame = VideoFrame::new(160, 90, color.repeat(160 * 90)).unwrap();
            let Some(packet) = encoder.encode(&frame, i % 17 == 0).unwrap() else {
                continue;
            };
            if !packet.keyframe {
                deltas += 1;
                continue;
            }
            let mut decoder = VideoDecoder::new().unwrap();
            let decoded = decoder.decode(&packet.data).unwrap().expect("keyframe");
            assert_eq!((decoded.width(), decoded.height()), (160, 90));
            keys += 1;
        }
        assert!(keys >= 3 && deltas > 0, "keys {keys}, deltas {deltas}");
    }

    #[test]
    fn av1_round_trip_preserves_markers_at_both_visible_corners() {
        const WIDTH: usize = 192;
        const HEIGHT: usize = 128;
        let mut rgba = [20, 20, 20, 255].repeat(WIDTH * HEIGHT);
        for y in 0..32 {
            for x in 0..32 {
                rgba[4 * (y * WIDTH + x) + 1] = 230;
                rgba[4 * ((HEIGHT - 1 - y) * WIDTH + WIDTH - 1 - x) + 2] = 230;
            }
        }
        let source = VideoFrame::new(WIDTH as u32, HEIGHT as u32, rgba).unwrap();
        let mut encoder = VideoEncoder::new(WIDTH, HEIGHT, 1_000_000).unwrap();
        let mut decoder = VideoDecoder::new().unwrap();
        // Allow the encoder to fill its lookahead without a wall-clock deadline.
        for i in 0..12 {
            let Some(packet) = encoder.encode(&source, i == 0).unwrap() else {
                continue;
            };
            let Some(frame) = decoder.decode(&packet.data).unwrap() else {
                continue;
            };
            assert_eq!(
                (frame.width(), frame.height()),
                (WIDTH as u32, HEIGHT as u32)
            );
            for (x, y, expected) in [
                (16, 16, [20u8, 230, 20]),
                (WIDTH / 2, HEIGHT / 2, [20, 20, 20]),
                (WIDTH - 16, HEIGHT - 16, [20, 20, 230]),
            ] {
                let offset = 4 * (y * WIDTH + x);
                let rgb = &frame.rgba()[offset..offset + 3];
                assert!(
                    rgb.iter().zip(expected).all(|(&a, b)| a.abs_diff(b) < 50),
                    "AV1 pixel at ({x}, {y}) was {rgb:?}, expected near {expected:?}"
                );
            }
            return;
        }
        panic!("AV1 encoder and decoder produced no picture");
    }

    #[test]
    fn video_decoder_rejects_oversized_and_invalid_packets() {
        let mut decoder = VideoDecoder::new().unwrap();
        assert!(decoder.decode(&[]).is_err());
        assert!(decoder.decode(&vec![0; MAX_PACKET + 1]).is_err());
        assert!(decoder.decode(&[255; 64]).is_err());
    }
}
