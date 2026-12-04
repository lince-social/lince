//! GIF pictures in motion: the product's "GIF video" (`05l` §2: at most 1920 × 1080 and 600
//! frames; a file of at most 32 MiB; frame delays of 20 ms or more; it plays once).
//!
//! ```text
//! open    one pass over the frames' headers, no pixel decoded: the timeline (when each frame
//!         begins, the duration) and the limits, checked before anything is allocated
//! advance the next frame composed onto the canvas: what the frame before asked for its
//!         rectangle (keep, clear, restore), then this frame's opaque pixels; the rectangle that
//!         changed is its damage
//! rewind  back to the first frame (a seek backwards)
//! release the canvas and the scratch go; the timeline stays
//! ```
//!
//! Nothing is decoded ahead and only one picture is ever held: the canvas, premultiplied RGBA8
//! (a GIF's pixels are opaque or absent). The file is read in order through the decoder's own
//! buffer, never held whole. DECISIONS.md MD-8.

use crate::error::Error;
use crate::exchange::{Layout, MediaNs, PixelFormat, union};
use std::io::{Read, Seek, SeekFrom};
use std::num::NonZeroU64;

/// The largest file read as a GIF.
pub const MAX_FILE_BYTES: u64 = 32 << 20;
/// The largest picture shown.
pub const MAX_SIZE: [u32; 2] = [1920, 1080];
/// The most frames played.
pub const MAX_FRAMES: usize = 600;
/// The shortest time a frame is shown.
pub const MIN_DELAY_NS: MediaNs = 20_000_000;
/// The most indexed pixels of one frame held while it is drawn. A frame may reach past the
/// picture (it is cut to it); one far larger than any picture is refused.
const MAX_FRAME_PIXELS: usize = 16 << 20;

/// When each frame of a GIF is shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Timeline {
    pub size: [u32; 2],
    /// When each frame begins, from 0.
    pub starts: Vec<MediaNs>,
    /// When the last frame ends.
    pub duration: MediaNs,
}

impl Timeline {
    pub fn frames(&self) -> usize {
        self.starts.len()
    }

    /// The frame shown at `at`: the last one that began at or before it (the first before 0).
    pub fn frame_at(&self, at: MediaNs) -> usize {
        self.starts.partition_point(|&s| s <= at).saturating_sub(1)
    }

    /// When frame `index` ends: the next one's beginning, or the duration.
    pub fn end(&self, index: usize) -> MediaNs {
        self.starts.get(index + 1).copied().unwrap_or(self.duration)
    }

    /// The layout of the canvas.
    pub fn layout(&self) -> Option<Layout> {
        Layout::new(self.size[0], self.size[1], PixelFormat::Rgba8)
    }
}

/// What the frame drawn last asked to be done with its rectangle before the next is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Dispose {
    Keep,
    Clear([u32; 4]),
    Restore([u32; 4]),
}

/// One frame composed onto the canvas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Composed {
    pub index: usize,
    /// The rectangle of the canvas that may differ from the frame before (`[x, y, w, h]`);
    /// empty when nothing changed.
    pub damage: [u32; 4],
}

enum Input<R: Read> {
    Reader(R),
    Decoder(Box<gif::Decoder<R>>),
    /// Mid-change, or lost to an error.
    None,
}

/// A GIF being played: its timeline, and the canvas with the frames composed so far.
pub struct Gif<R: Read + Seek> {
    input: Input<R>,
    timeline: Timeline,
    /// One word a texel, its bytes R, G, B, A in memory (premultiplied RGBA8), `size[0] ×
    /// size[1]`; empty until the first frame and after `release`.
    canvas: Vec<u32>,
    dispose: Dispose,
    /// The canvas under the frame drawn last, when it asked to be restored.
    saved: Vec<u32>,
    /// The frame being drawn, as palette indices.
    indices: Vec<u8>,
    /// The frame `advance` composes next.
    next: usize,
}

impl<R: Read + Seek> std::fmt::Debug for Gif<R> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Gif")
            .field("size", &self.timeline.size)
            .field("frames", &self.timeline.frames())
            .field("next", &self.next)
            .finish_non_exhaustive()
    }
}

fn options() -> gif::DecodeOptions {
    let mut options = gif::DecodeOptions::new();
    options.set_color_output(gif::ColorOutput::Indexed);
    if let Some(limit) = NonZeroU64::new(MAX_FRAME_PIXELS as u64) {
        options.set_memory_limit(gif::MemoryLimit::Bytes(limit));
    }
    options
}

fn decode_error(e: gif::DecodingError) -> Error {
    Error::Decode(e.to_string())
}

/// How long a frame is shown: its delay in hundredths of a second, never under the minimum.
fn delay_ns(frame: &gif::Frame<'_>) -> MediaNs {
    (MediaNs::from(frame.delay) * 10_000_000).max(MIN_DELAY_NS)
}

impl<R: Read + Seek> Gif<R> {
    /// Reads the frames' headers (no pixel is decoded) and checks the product's limits, before
    /// anything is allocated for a picture. The reader is left at its start.
    pub fn open(reader: R) -> Result<Gif<R>, Error> {
        let mut decoder = options().read_info(reader).map_err(|_| Error::NotGif)?;
        let size = [u32::from(decoder.width()), u32::from(decoder.height())];
        if size[0] > MAX_SIZE[0] || size[1] > MAX_SIZE[1] {
            return Err(Error::TooLarge { limit: MAX_SIZE });
        }
        if size[0] == 0 || size[1] == 0 {
            return Err(Error::Empty);
        }
        let mut starts = Vec::new();
        let mut at: MediaNs = 0;
        while let Some(frame) = decoder.next_frame_info().map_err(decode_error)? {
            if starts.len() == MAX_FRAMES {
                return Err(Error::TooManyFrames { limit: MAX_FRAMES });
            }
            starts.push(at);
            at += delay_ns(frame);
        }
        if starts.is_empty() {
            return Err(Error::Empty);
        }
        let mut gif = Gif {
            input: Input::Reader(decoder.into_inner().into_inner()),
            timeline: Timeline {
                size,
                starts,
                duration: at,
            },
            canvas: Vec::new(),
            dispose: Dispose::Keep,
            saved: Vec::new(),
            indices: Vec::new(),
            next: 0,
        };
        gif.rewind()?;
        Ok(gif)
    }

    pub fn timeline(&self) -> &Timeline {
        &self.timeline
    }

    /// The frame [`Gif::advance`] composes next.
    pub fn next_index(&self) -> usize {
        self.next
    }

    /// The picture with every frame so far composed onto it: premultiplied RGBA8 rows. Empty
    /// before the first frame and after [`Gif::release`].
    pub fn canvas(&self) -> &[u8] {
        bytemuck::cast_slice(&self.canvas)
    }

    /// Back to before the first frame.
    pub fn rewind(&mut self) -> Result<(), Error> {
        let mut reader = match std::mem::replace(&mut self.input, Input::None) {
            Input::Reader(r) => r,
            Input::Decoder(d) => d.into_inner().into_inner(),
            Input::None => {
                return Err(Error::Decode(
                    "the file was lost to an earlier error".into(),
                ));
            }
        };
        reader
            .seek(SeekFrom::Start(0))
            .map_err(|e| Error::Open(e.to_string()))?;
        self.input = Input::Reader(reader);
        self.canvas.fill(0);
        self.dispose = Dispose::Keep;
        self.next = 0;
        Ok(())
    }

    /// Frees the canvas and the scratch memory. The next frame composed must be the first: call
    /// [`Gif::rewind`] before [`Gif::advance`].
    pub fn release(&mut self) {
        self.canvas = Vec::new();
        self.saved = Vec::new();
        self.indices = Vec::new();
        self.next = self.timeline.frames();
    }

    /// Composes the next frame onto the canvas. `None` after the last one.
    pub fn advance(&mut self) -> Result<Option<Composed>, Error> {
        if self.next >= self.timeline.frames() {
            return Ok(None);
        }
        let [cw, ch] = self.timeline.size;
        let (cw, ch) = (cw as usize, ch as usize);
        if self.canvas.is_empty() {
            self.canvas = vec![0; cw * ch];
        }
        let mut decoder = match std::mem::replace(&mut self.input, Input::None) {
            Input::Decoder(d) => d,
            Input::Reader(r) => Box::new(options().read_info(r).map_err(|_| Error::NotGif)?),
            Input::None => {
                return Err(Error::Decode(
                    "the file was lost to an earlier error".into(),
                ));
            }
        };
        let Some(frame) = decoder.next_frame_info().map_err(decode_error)? else {
            return Err(Error::Decode(
                "the file has fewer frames than when it was opened".into(),
            ));
        };
        let (left, top, fw, fh) = (
            usize::from(frame.left),
            usize::from(frame.top),
            usize::from(frame.width),
            usize::from(frame.height),
        );
        let (method, transparent) = (frame.dispose, frame.transparent);
        let pixels = fw * fh;
        if pixels > MAX_FRAME_PIXELS {
            return Err(Error::TooLarge { limit: MAX_SIZE });
        }

        let mut damage = [0u32; 4];
        match std::mem::replace(&mut self.dispose, Dispose::Keep) {
            Dispose::Keep => {}
            Dispose::Clear(r) => {
                for y in r[1] as usize..(r[1] + r[3]) as usize {
                    let at = y * cw + r[0] as usize;
                    self.canvas[at..at + r[2] as usize].fill(0);
                }
                damage = r;
            }
            Dispose::Restore(r) => {
                let n = r[2] as usize;
                for (k, y) in (r[1] as usize..(r[1] + r[3]) as usize).enumerate() {
                    let at = y * cw + r[0] as usize;
                    self.canvas[at..at + n].copy_from_slice(&self.saved[k * n..(k + 1) * n]);
                }
                damage = r;
            }
        }

        let (x0, y0) = (left.min(cw), top.min(ch));
        let (x1, y1) = ((left + fw).min(cw), (top + fh).min(ch));
        let rect = (x0 < x1 && y0 < y1).then_some([
            x0 as u32,
            y0 as u32,
            (x1 - x0) as u32,
            (y1 - y0) as u32,
        ]);

        self.dispose = match (method, rect) {
            (gif::DisposalMethod::Background, Some(r)) => Dispose::Clear(r),
            (gif::DisposalMethod::Previous, Some(r)) => {
                let n = r[2] as usize;
                self.saved.clear();
                self.saved.reserve(n * r[3] as usize);
                for y in y0..y1 {
                    let at = y * cw + x0;
                    self.saved.extend_from_slice(&self.canvas[at..at + n]);
                }
                Dispose::Restore(r)
            }
            _ => Dispose::Keep,
        };

        if pixels > 0 {
            self.indices.clear();
            self.indices.resize(pixels, 0);
            decoder
                .read_into_buffer(&mut self.indices)
                .map_err(decode_error)?;
        }
        if let Some(r) = rect {
            let mut colours = [0u32; 256];
            for (colour, &[r, g, b]) in colours
                .iter_mut()
                .zip(decoder.palette().map_err(decode_error)?.as_chunks::<3>().0)
            {
                *colour = u32::from_ne_bytes([r, g, b, 255]);
            }
            if let Some(t) = transparent {
                colours[usize::from(t)] = 0;
            }
            for y in y0..y1 {
                let src = &self.indices[(y - top) * fw + (x0 - left)..][..x1 - x0];
                let dst = &mut self.canvas[y * cw + x0..][..x1 - x0];
                for (texel, &index) in dst.iter_mut().zip(src) {
                    let colour = colours[usize::from(index)];
                    *texel = if colour != 0 { colour } else { *texel };
                }
            }
            damage = union(damage, r);
        }
        self.input = Input::Decoder(decoder);
        self.next += 1;
        Ok(Some(Composed {
            index: self.next - 1,
            damage,
        }))
    }
}

/// A GIF file as the media thread drives it.
pub(crate) struct GifEngine {
    gif: Gif<std::fs::File>,
    /// The next frame follows a jump: it is whole.
    fresh: bool,
}

impl std::fmt::Debug for GifEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GifEngine")
            .field("gif", &self.gif)
            .finish_non_exhaustive()
    }
}

impl GifEngine {
    /// Opens the file at `path`: its size is checked before a byte is read.
    pub fn open(path: &std::path::Path) -> Result<GifEngine, Error> {
        let file = std::fs::File::open(path).map_err(|e| Error::Open(e.to_string()))?;
        let len = file
            .metadata()
            .map_err(|e| Error::Open(e.to_string()))?
            .len();
        if len > MAX_FILE_BYTES {
            return Err(Error::FileTooLarge {
                limit: MAX_FILE_BYTES,
            });
        }
        Ok(GifEngine {
            gif: Gif::open(file)?,
            fresh: true,
        })
    }
}

impl crate::source::Engine for GifEngine {
    fn info(&self) -> crate::player::Info {
        let t = self.gif.timeline();
        crate::player::Info {
            size: t.size,
            duration: Some(t.duration),
            frames: Some(t.frames() as u32),
            rate: None,
            sound: false,
        }
    }

    fn layout(&self) -> Layout {
        self.gif
            .timeline()
            .layout()
            .unwrap_or_else(unreachable_layout)
    }

    fn seek(&mut self, at: MediaNs) -> Result<(), Error> {
        let target = self.gif.timeline().frame_at(at);
        if self.gif.canvas().is_empty() || self.gif.next_index() > target {
            self.gif.rewind()?;
        }
        while self.gif.next_index() < target {
            self.gif.advance()?;
        }
        self.fresh = true;
        Ok(())
    }

    fn catch_up(&mut self, pos: MediaNs) -> Result<bool, Error> {
        let t = self.gif.timeline();
        let next = self.gif.next_index();
        if next >= t.frames() || t.end(next) > pos {
            return Ok(false);
        }
        self.seek(pos)?;
        Ok(true)
    }

    fn frame(
        &mut self,
        mem: &mut [u8],
        _pos: MediaNs,
        _owed: bool,
    ) -> Result<crate::source::Step, Error> {
        let Some(composed) = self.gif.advance()? else {
            return Ok(crate::source::Step::End {
                at: self.gif.timeline().duration,
            });
        };
        let canvas = self.gif.canvas();
        let Some(target) = mem.get_mut(..canvas.len()) else {
            return Err(Error::Decode(
                "the frame memory is smaller than a frame".into(),
            ));
        };
        target.copy_from_slice(canvas);
        let damage = (!std::mem::take(&mut self.fresh)).then_some(composed.damage);
        Ok(crate::source::Step::Frame {
            pts: self.gif.timeline().starts[composed.index],
            damage,
        })
    }

    fn fds(&self) -> [Option<std::os::fd::BorrowedFd<'_>>; 2] {
        [None, None]
    }

    fn release(&mut self) {
        self.gif.release();
    }
}

/// A canvas of at least one texel within the product's limit always has a layout.
fn unreachable_layout() -> Layout {
    Layout::new(1, 1, PixelFormat::Rgba8).expect("one texel is a layout")
}

#[cfg(test)]
pub(crate) mod testing {
    //! GIF files made in memory for tests.

    /// A palette of eight colours: black, red, green, blue, yellow, magenta, cyan, white.
    pub const PALETTE: [u8; 24] = [
        0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 0, 255, 0, 255, 0, 255, 255, 255, 255,
        255,
    ];

    /// One frame of a test GIF: a rectangle of one palette index (or of the pixels given).
    #[derive(Clone, Debug)]
    pub struct TestFrame {
        pub rect: [u16; 4],
        pub pixels: Vec<u8>,
        pub delay_cs: u16,
        pub dispose: gif::DisposalMethod,
        pub transparent: Option<u8>,
        pub interlaced: bool,
    }

    impl TestFrame {
        /// A rectangle `[x, y, w, h]` filled with palette index `index`, shown for `delay_cs`
        /// hundredths of a second.
        pub fn solid(rect: [u16; 4], index: u8, delay_cs: u16) -> TestFrame {
            TestFrame {
                rect,
                pixels: vec![index; usize::from(rect[2]) * usize::from(rect[3])],
                delay_cs,
                dispose: gif::DisposalMethod::Keep,
                transparent: None,
                interlaced: false,
            }
        }

        pub fn dispose(mut self, method: gif::DisposalMethod) -> TestFrame {
            self.dispose = method;
            self
        }

        pub fn transparent(mut self, index: u8) -> TestFrame {
            self.transparent = Some(index);
            self
        }

        pub fn interlaced(mut self) -> TestFrame {
            self.interlaced = true;
            self
        }

        pub fn pixels(mut self, pixels: Vec<u8>) -> TestFrame {
            assert_eq!(pixels.len(), self.pixels.len());
            self.pixels = pixels;
            self
        }
    }

    /// The bytes of a GIF of `size` with these frames.
    pub fn gif_bytes(size: [u16; 2], frames: &[TestFrame]) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut encoder =
                gif::Encoder::new(&mut out, size[0], size[1], &PALETTE).expect("a GIF header");
            for f in frames {
                let mut frame = gif::Frame::from_indexed_pixels(
                    f.rect[2],
                    f.rect[3],
                    f.pixels.clone(),
                    f.transparent,
                );
                (
                    frame.left,
                    frame.top,
                    frame.delay,
                    frame.dispose,
                    frame.interlaced,
                ) = (f.rect[0], f.rect[1], f.delay_cs, f.dispose, f.interlaced);
                encoder.write_frame(&frame).expect("a frame");
            }
        }
        out
    }

    /// The colour of palette index `index` as a premultiplied RGBA8 texel.
    pub fn colour(index: u8) -> [u8; 4] {
        let at = usize::from(index) * 3;
        [PALETTE[at], PALETTE[at + 1], PALETTE[at + 2], 255]
    }
}

#[cfg(test)]
mod tests {
    use super::testing::*;
    use super::*;
    use gif::DisposalMethod::{Background, Previous};
    use std::io::Cursor;

    const MS: MediaNs = 1_000_000;

    fn open(bytes: Vec<u8>) -> Gif<Cursor<Vec<u8>>> {
        Gif::open(Cursor::new(bytes)).expect("a GIF")
    }

    fn texel(gif: &Gif<Cursor<Vec<u8>>>, x: usize, y: usize) -> [u8; 4] {
        let at = (y * gif.timeline().size[0] as usize + x) * 4;
        let c = gif.canvas();
        [c[at], c[at + 1], c[at + 2], c[at + 3]]
    }

    /// Every frame as the `image` crate composes it (the decoder the product used).
    fn reference(bytes: &[u8]) -> Vec<Vec<u8>> {
        use image::AnimationDecoder;
        let decoder =
            image::codecs::gif::GifDecoder::new(Cursor::new(bytes)).expect("the reference decoder");
        decoder
            .into_frames()
            .map(|f| f.expect("a reference frame").into_buffer().into_raw())
            .collect()
    }

    #[test]
    fn opening_reads_the_timeline_without_decoding_a_pixel() {
        let bytes = gif_bytes(
            [4, 4],
            &[
                TestFrame::solid([0, 0, 4, 4], 1, 10),
                TestFrame::solid([0, 0, 4, 4], 2, 0),
                TestFrame::solid([0, 0, 2, 2], 3, 25),
            ],
        );
        let gif = open(bytes);
        let t = gif.timeline();
        assert_eq!((t.size, t.frames(), t.duration), ([4, 4], 3, 370 * MS));
        assert_eq!(t.starts, vec![0, 100 * MS, 120 * MS]);
        assert_eq!(
            (t.end(0), t.end(1), t.end(2)),
            (100 * MS, 120 * MS, 370 * MS)
        );
        assert_eq!(
            (
                t.frame_at(-5),
                t.frame_at(0),
                t.frame_at(99 * MS),
                t.frame_at(100 * MS),
                t.frame_at(119 * MS),
                t.frame_at(120 * MS),
                t.frame_at(i64::MAX)
            ),
            (0, 0, 0, 1, 1, 2, 2)
        );
        assert!(
            gif.canvas().is_empty(),
            "nothing is allocated for the picture until a frame is composed"
        );
        assert_eq!(gif.next_index(), 0);
    }

    #[test]
    fn the_products_limits_refuse_a_file_before_anything_is_allocated() {
        assert_eq!(
            Gif::open(Cursor::new(b"not a gif at all".to_vec())).err(),
            Some(Error::NotGif)
        );
        let wide = gif_bytes([1921, 4], &[TestFrame::solid([0, 0, 1, 1], 1, 10)]);
        assert_eq!(
            Gif::open(Cursor::new(wide)).err(),
            Some(Error::TooLarge { limit: MAX_SIZE })
        );
        let tall = gif_bytes([4, 1081], &[TestFrame::solid([0, 0, 1, 1], 1, 10)]);
        assert_eq!(
            Gif::open(Cursor::new(tall)).err(),
            Some(Error::TooLarge { limit: MAX_SIZE })
        );
        let frames: Vec<TestFrame> = (0..MAX_FRAMES + 1)
            .map(|i| TestFrame::solid([0, 0, 1, 1], (i % 8) as u8, 2))
            .collect();
        assert_eq!(
            Gif::open(Cursor::new(gif_bytes([2, 2], &frames))).err(),
            Some(Error::TooManyFrames { limit: MAX_FRAMES })
        );
        let most = open(gif_bytes([2, 2], &frames[..MAX_FRAMES]));
        assert_eq!(most.timeline().frames(), MAX_FRAMES);
        assert!(matches!(
            Gif::open(Cursor::new(gif_bytes([2, 2], &[]))).err(),
            Some(Error::Empty | Error::NotGif)
        ));
        let largest = open(gif_bytes(
            [1920, 1080],
            &[TestFrame::solid([0, 0, 1, 1], 1, 10)],
        ));
        assert_eq!(largest.timeline().size, MAX_SIZE);
    }

    #[test]
    fn frames_are_composed_as_the_reference_decoder_composes_them() {
        let stripes: Vec<u8> = (0..6 * 5).map(|i| if i % 2 == 0 { 7 } else { 0 }).collect();
        let cases: Vec<(&str, Vec<TestFrame>)> = vec![
            (
                "whole frames",
                vec![
                    TestFrame::solid([0, 0, 8, 6], 1, 5),
                    TestFrame::solid([0, 0, 8, 6], 2, 5),
                ],
            ),
            (
                "a small frame kept over the first",
                vec![
                    TestFrame::solid([0, 0, 8, 6], 3, 5),
                    TestFrame::solid([2, 1, 3, 2], 4, 5),
                    TestFrame::solid([6, 4, 2, 2], 5, 5),
                ],
            ),
            (
                "transparent pixels leave what was there",
                vec![
                    TestFrame::solid([0, 0, 8, 6], 1, 5),
                    TestFrame::solid([1, 1, 6, 5], 6, 5)
                        .pixels(stripes.clone())
                        .transparent(0),
                ],
            ),
            (
                "a first frame with holes is transparent there",
                vec![
                    TestFrame::solid([1, 1, 6, 5], 6, 5)
                        .pixels(stripes.clone())
                        .transparent(7),
                ],
            ),
            (
                "cleared before the next",
                vec![
                    TestFrame::solid([0, 0, 8, 6], 2, 5),
                    TestFrame::solid([1, 1, 4, 3], 4, 5).dispose(Background),
                    TestFrame::solid([5, 3, 2, 2], 5, 5),
                ],
            ),
            (
                "restored before the next",
                vec![
                    TestFrame::solid([0, 0, 8, 6], 2, 5),
                    TestFrame::solid([1, 1, 4, 3], 4, 5).dispose(Previous),
                    TestFrame::solid([5, 3, 2, 2], 5, 5),
                    TestFrame::solid([0, 0, 1, 1], 6, 5),
                ],
            ),
            (
                "interlaced rows",
                vec![
                    TestFrame::solid([0, 0, 6, 5], 1, 5)
                        .pixels(stripes.clone())
                        .interlaced(),
                    TestFrame::solid([0, 0, 8, 6], 3, 5),
                ],
            ),
        ];
        for (name, frames) in cases {
            let bytes = gif_bytes([8, 6], &frames);
            let want = reference(&bytes);
            let mut gif = open(bytes);
            assert_eq!(
                want.len(),
                frames.len(),
                "{name}: the reference decodes every frame"
            );
            for (k, expected) in want.iter().enumerate() {
                let composed = gif.advance().expect("decodes").expect("a frame");
                assert_eq!(composed.index, k, "{name}");
                assert_eq!(gif.canvas(), &expected[..], "{name}: frame {k}");
            }
            assert_eq!(
                gif.advance().expect("decodes"),
                None,
                "{name}: nothing after the last frame"
            );
        }
    }

    #[test]
    fn damage_covers_every_texel_that_changed_and_little_more() {
        let frames = vec![
            TestFrame::solid([0, 0, 16, 12], 1, 5),
            TestFrame::solid([2, 3, 4, 2], 2, 5).dispose(Background),
            TestFrame::solid([10, 8, 3, 3], 3, 5).dispose(Previous),
            TestFrame::solid([0, 0, 2, 2], 4, 5),
            TestFrame::solid([15, 11, 1, 1], 5, 5),
        ];
        let mut gif = open(gif_bytes([16, 12], &frames));
        let want = [
            [0, 0, 16, 12],
            [2, 3, 4, 2],
            [2, 3, 11, 8],
            [0, 0, 13, 11],
            [15, 11, 1, 1],
        ];
        let mut before = vec![0u8; 16 * 12 * 4];
        for (k, want) in want.iter().enumerate() {
            let composed = gif.advance().expect("decodes").expect("a frame");
            assert_eq!(composed.damage, *want, "frame {k}");
            let [x, y, w, h] = composed.damage.map(|v| v as usize);
            for (i, (a, b)) in before
                .as_chunks::<4>()
                .0
                .iter()
                .zip(gif.canvas().as_chunks::<4>().0)
                .enumerate()
            {
                let (px, py) = (i % 16, i / 16);
                let inside = px >= x && px < x + w && py >= y && py < y + h;
                assert!(
                    inside || a == b,
                    "frame {k}: texel ({px}, {py}) changed outside the damage"
                );
            }
            before.copy_from_slice(gif.canvas());
        }
        let mut gif = open(gif_bytes([16, 12], &frames));
        for _ in 0..3 {
            gif.advance().expect("decodes");
        }
        assert_eq!(texel(&gif, 3, 4), [0, 0, 0, 0], "cleared to transparent");
        assert_eq!(texel(&gif, 11, 9), colour(3));
        gif.advance().expect("decodes");
        assert_eq!(
            texel(&gif, 11, 9),
            colour(1),
            "restored to the first frame's colour"
        );
    }

    #[test]
    fn a_frame_reaching_past_the_picture_is_cut_to_it() {
        let pixels: Vec<u8> = (0..36)
            .map(|i| if i % 6 < 3 && i / 6 < 3 { 2 } else { 3 })
            .collect();
        let frames = vec![
            TestFrame::solid([0, 0, 8, 6], 1, 5),
            TestFrame::solid([5, 3, 6, 6], 2, 5).pixels(pixels),
            TestFrame::solid([8, 6, 2, 2], 4, 5),
        ];
        let mut gif = open(gif_bytes([8, 6], &frames));
        gif.advance().expect("decodes");
        assert_eq!(
            gif.advance().expect("decodes").map(|c| c.damage),
            Some([5, 3, 3, 3])
        );
        assert_eq!(
            (texel(&gif, 5, 3), texel(&gif, 7, 5), texel(&gif, 4, 3)),
            (colour(2), colour(2), colour(1))
        );
        assert_eq!(
            gif.advance().expect("decodes").map(|c| c.damage),
            Some([0; 4])
        );
    }

    #[test]
    fn rewinding_starts_again_from_the_first_frame_and_releasing_frees_the_canvas() {
        let frames = vec![
            TestFrame::solid([0, 0, 4, 4], 1, 5),
            TestFrame::solid([1, 1, 2, 2], 2, 5),
            TestFrame::solid([0, 0, 1, 1], 3, 5),
        ];
        let mut gif = open(gif_bytes([4, 4], &frames));
        gif.advance().expect("decodes");
        gif.advance().expect("decodes");
        let second = gif.canvas().to_vec();
        gif.advance().expect("decodes");
        gif.rewind().expect("rewinds");
        assert_eq!(gif.next_index(), 0);
        assert!(
            gif.canvas().iter().all(|&b| b == 0),
            "the canvas is clear again"
        );
        gif.advance().expect("decodes");
        gif.advance().expect("decodes");
        assert_eq!(
            gif.canvas(),
            &second[..],
            "the same picture after the same frames"
        );
        gif.release();
        assert!(gif.canvas().is_empty());
        assert_eq!(
            gif.advance().expect("nothing to decode"),
            None,
            "released: nothing is composed until it is rewound"
        );
        gif.rewind().expect("rewinds");
        gif.advance().expect("decodes");
        gif.advance().expect("decodes");
        assert_eq!(gif.canvas(), &second[..]);
    }

    #[test]
    fn a_file_cut_short_is_an_error_at_its_frame_and_never_a_panic() {
        let frames: Vec<TestFrame> = (0..4)
            .map(|i| TestFrame::solid([0, 0, 32, 32], i + 1, 5))
            .collect();
        let whole = gif_bytes([32, 32], &frames);
        for cut in [whole.len() - 3, whole.len() - 20, whole.len() / 2, 20] {
            let part = whole[..cut].to_vec();
            match Gif::open(Cursor::new(part)) {
                Err(e) => assert!(
                    matches!(e, Error::Decode(_) | Error::NotGif | Error::Empty),
                    "cut at {cut}: {e:?}"
                ),
                Ok(mut gif) => {
                    let mut failed = false;
                    for _ in 0..gif.timeline().frames() {
                        match gif.advance() {
                            Ok(Some(_)) => {}
                            Ok(None) => break,
                            Err(e) => {
                                assert!(matches!(e, Error::Decode(_)), "cut at {cut}: {e:?}");
                                failed = true;
                                break;
                            }
                        }
                    }
                    let _ = failed;
                }
            }
        }
    }
}
