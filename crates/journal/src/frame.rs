//! Checksummed frames: how entries and snapshot items are laid out in a file.
//!
//! A frame is `mark (4) · length (4) · CRC-32C of length and payload (4) · payload`. The mark lets a
//! reader find the next frame after damage; the checksum decides whether a frame is whole. A
//! damaged region followed by good frames is skipped and reported; damage that reaches the end of
//! the file is a torn tail, what a crash in the middle of a write leaves, and ends the file.

/// Marks the start of a frame: "LJN1" read as little-endian bytes.
pub const MARK: [u8; 4] = *b"LJN1";

/// Bytes before a frame's payload.
pub const HEADER: usize = 12;

/// Largest payload accepted; anything claiming more is damage.
pub const MAX_PAYLOAD: usize = 64 << 20;

const CASTAGNOLI: crc::Crc<u32, crc::Table<16>> =
    crc::Crc::<u32, crc::Table<16>>::new(&crc::CRC_32_ISCSI);

/// CRC-32C over the concatenation of `parts`.
pub fn crc32c(parts: &[&[u8]]) -> u32 {
    let mut digest = CASTAGNOLI.digest();
    for part in parts {
        digest.update(part);
    }
    digest.finalize()
}

/// Starts a frame at the end of `out`; the payload is appended next, then [`end`] closes it.
pub fn begin(out: &mut Vec<u8>) -> usize {
    let start = out.len();
    out.extend_from_slice(&MARK);
    out.extend_from_slice(&[0; 8]);
    start
}

/// Fills in the length and checksum of the frame begun at `start`.
pub fn end(out: &mut [u8], start: usize) {
    let len = (out.len() - start - HEADER) as u32;
    let len_bytes = len.to_le_bytes();
    let crc = crc32c(&[&len_bytes, &out[start + HEADER..]]);
    out[start + 4..start + 8].copy_from_slice(&len_bytes);
    out[start + 8..start + 12].copy_from_slice(&crc.to_le_bytes());
}

/// Appends a whole frame around `payload`.
pub fn push(out: &mut Vec<u8>, payload: &[u8]) {
    let start = begin(out);
    out.extend_from_slice(payload);
    end(out, start);
}

/// What the reader found at its position.
#[derive(Debug, PartialEq, Eq)]
pub enum Step<'a> {
    /// A whole frame; its payload starts at `at` in the buffer.
    Frame { at: usize, payload: &'a [u8] },
    /// Damage from `from` to `to`, after which the next good frame begins.
    Skipped { from: usize, to: usize },
    /// Damage or an incomplete frame running to the end, starting at `at`.
    Torn { at: usize },
}

/// Iterates over the frames of `buf` from `start`.
pub struct Frames<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Frames<'a> {
    pub fn new(buf: &'a [u8], start: usize) -> Frames<'a> {
        Frames {
            buf,
            pos: start.min(buf.len()),
        }
    }

    /// The whole frame at `at`, if there is one.
    fn frame_at(&self, at: usize) -> Option<(&'a [u8], usize)> {
        let rest = self.buf.get(at..)?;
        if rest.len() < HEADER || rest[..4] != MARK {
            return None;
        }
        let len_bytes: [u8; 4] = rest[4..8].try_into().ok()?;
        let len = u32::from_le_bytes(len_bytes) as usize;
        if len > MAX_PAYLOAD || rest.len() - HEADER < len {
            return None;
        }
        let crc = u32::from_le_bytes(rest[8..12].try_into().ok()?);
        let payload = &rest[HEADER..HEADER + len];
        (crc32c(&[&len_bytes, payload]) == crc).then_some((payload, at + HEADER + len))
    }
}

impl<'a> Iterator for Frames<'a> {
    type Item = Step<'a>;

    fn next(&mut self) -> Option<Step<'a>> {
        if self.pos >= self.buf.len() {
            return None;
        }
        let at = self.pos;
        if let Some((payload, next)) = self.frame_at(at) {
            self.pos = next;
            return Some(Step::Frame {
                at: at + HEADER,
                payload,
            });
        }
        let mut probe = at + 1;
        while probe + HEADER <= self.buf.len() {
            match self.buf[probe..].windows(4).position(|w| w == MARK) {
                None => break,
                Some(offset) => {
                    let candidate = probe + offset;
                    if self.frame_at(candidate).is_some() {
                        self.pos = candidate;
                        return Some(Step::Skipped {
                            from: at,
                            to: candidate,
                        });
                    }
                    probe = candidate + 1;
                }
            }
        }
        self.pos = self.buf.len();
        Some(Step::Torn { at })
    }
}

/// Header of a journal segment file.
pub const SEGMENT_MAGIC: [u8; 8] = *b"LINCEJNL";
/// Header of a snapshot file.
pub const SNAPSHOT_MAGIC: [u8; 8] = *b"LINCESNP";
/// The file format version written by this code.
pub const FORMAT: u32 = 1;
/// Bytes in a segment header.
pub const SEGMENT_HEADER: usize = 24;

/// The header of a segment whose first entry has sequence number `base`.
pub fn segment_header(base: u64) -> Vec<u8> {
    let mut out = Vec::with_capacity(SEGMENT_HEADER);
    out.extend_from_slice(&SEGMENT_MAGIC);
    out.extend_from_slice(&FORMAT.to_le_bytes());
    out.extend_from_slice(&base.to_le_bytes());
    let crc = crc32c(&[&out]);
    out.extend_from_slice(&crc.to_le_bytes());
    out
}

/// The base sequence number of a segment, if its header is whole and of a known format.
pub fn read_segment_header(buf: &[u8]) -> Option<u64> {
    let head = buf.get(..SEGMENT_HEADER)?;
    let crc = u32::from_le_bytes(head[20..24].try_into().ok()?);
    if head[..8] != SEGMENT_MAGIC || crc32c(&[&head[..20]]) != crc {
        return None;
    }
    let format = u32::from_le_bytes(head[8..12].try_into().ok()?);
    (format == FORMAT).then(|| u64::from_le_bytes(head[12..20].try_into().unwrap_or_default()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frames(payloads: &[&[u8]]) -> Vec<u8> {
        let mut out = Vec::new();
        for p in payloads {
            push(&mut out, p);
        }
        out
    }

    #[test]
    fn crc32c_check_value() {
        assert_eq!(crc32c(&[b"123456789"]), 0xE306_9283);
        assert_eq!(crc32c(&[b"1234", b"56789"]), 0xE306_9283);
    }

    #[test]
    fn reads_back_every_frame() {
        let buf = frames(&[b"one", b"", b"three"]);
        let got: Vec<_> = Frames::new(&buf, 0)
            .map(|s| match s {
                Step::Frame { payload, .. } => payload.to_vec(),
                other => panic!("unexpected {other:?}"),
            })
            .collect();
        assert_eq!(got, [b"one".to_vec(), b"".to_vec(), b"three".to_vec()]);
    }

    #[test]
    fn a_torn_tail_ends_the_file_at_every_cut() {
        let buf = frames(&[b"first frame", b"second frame"]);
        let first_end = HEADER + 11;
        for cut in first_end + 1..buf.len() {
            let steps: Vec<_> = Frames::new(&buf[..cut], 0).collect();
            assert!(matches!(steps[0], Step::Frame { .. }));
            assert_eq!(steps[1], Step::Torn { at: first_end }, "cut at {cut}");
            assert_eq!(steps.len(), 2);
        }
    }

    #[test]
    fn damage_in_the_middle_is_skipped_and_named() {
        let mut buf = frames(&[b"aaaaaaaa", b"bbbbbbbb", b"cccccccc"]);
        let second = HEADER + 8;
        buf[second + HEADER + 3] ^= 0x40;
        let steps: Vec<_> = Frames::new(&buf, 0).collect();
        assert!(matches!(
            steps[0],
            Step::Frame {
                payload: b"aaaaaaaa",
                ..
            }
        ));
        assert_eq!(
            steps[1],
            Step::Skipped {
                from: second,
                to: 2 * second
            }
        );
        assert!(matches!(
            steps[2],
            Step::Frame {
                payload: b"cccccccc",
                ..
            }
        ));
    }

    #[test]
    fn segment_headers() {
        let h = segment_header(77);
        assert_eq!(read_segment_header(&h), Some(77));
        let mut bad = h.clone();
        bad[13] ^= 1;
        assert_eq!(read_segment_header(&bad), None);
        assert_eq!(read_segment_header(&h[..10]), None);
    }
}
