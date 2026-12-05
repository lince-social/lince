//! Length-prefixed frames over the socket pair: a little-endian `u32` length, then the message in
//! `postcard`. A frame is at most [`MAX_FRAME`] bytes: inputs never travel in frames, only their
//! descriptors' numbers.

use std::io::{self, Read, Write};

use serde::Serialize;
use serde::de::DeserializeOwned;

/// The longest message a frame carries.
pub const MAX_FRAME: usize = 1 << 20;

fn invalid(why: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why.to_string())
}

/// Writes `value` as one frame; returns the bytes written.
pub fn write<T: Serialize>(mut to: impl Write, value: &T) -> io::Result<u64> {
    let body = postcard::to_allocvec(value).map_err(invalid)?;
    if body.len() > MAX_FRAME {
        return Err(invalid("a frame is longer than the limit"));
    }
    let len = u32::try_from(body.len()).map_err(invalid)?;
    let mut framed = Vec::with_capacity(4 + body.len());
    framed.extend_from_slice(&len.to_le_bytes());
    framed.extend_from_slice(&body);
    to.write_all(&framed)?;
    to.flush()?;
    Ok(framed.len() as u64)
}

/// Reads one frame; returns the message and the bytes read.
pub fn read<T: DeserializeOwned>(mut from: impl Read) -> io::Result<(T, u64)> {
    let mut head = [0u8; 4];
    from.read_exact(&mut head)?;
    let len = u32::from_le_bytes(head) as usize;
    if len > MAX_FRAME {
        return Err(invalid("a frame is longer than the limit"));
    }
    let mut body = vec![0u8; len];
    from.read_exact(&mut body)?;
    let value = postcard::from_bytes(&body).map_err(invalid)?;
    Ok((value, 4 + len as u64))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{Job, Probe, ToWorker};

    #[test]
    fn a_frame_reads_back_and_a_long_one_is_refused() {
        let job = ToWorker::Run(Job::Probe(Probe::Allocate {
            step: 4,
            ceiling: 16,
        }));
        let mut bytes = Vec::new();
        let written = write(&mut bytes, &job).expect("written");
        assert_eq!(written, bytes.len() as u64);
        let (back, read_len): (ToWorker, u64) = read(bytes.as_slice()).expect("read");
        assert_eq!(back, job);
        assert_eq!(read_len, written);

        let mut long = (u32::try_from(MAX_FRAME).unwrap() + 1)
            .to_le_bytes()
            .to_vec();
        long.extend_from_slice(&[0; 8]);
        let refused: io::Result<(ToWorker, u64)> = read(long.as_slice());
        assert_eq!(
            refused.map(|_| ()).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );

        let truncated = &bytes[..bytes.len() - 1];
        let short: io::Result<(ToWorker, u64)> = read(truncated);
        assert_eq!(
            short.map(|_| ()).unwrap_err().kind(),
            io::ErrorKind::UnexpectedEof
        );
    }
}
