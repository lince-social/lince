//! Why a source stopped or was refused. A source that fails ends in an error state a component can
//! show; it never hangs and never takes the interface down with it.

use std::fmt;

/// Why a source was refused or stopped. `Display` gives the text a component shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The file or address could not be opened or read.
    Open(String),
    /// The file is larger than the product reads (`limit` bytes).
    FileTooLarge { limit: u64 },
    /// Not a GIF, where one was asked for.
    NotGif,
    /// The picture is larger than the product shows.
    TooLarge { limit: [u32; 2] },
    /// More frames than the product plays.
    TooManyFrames { limit: usize },
    /// The data could not be decoded.
    Decode(String),
    /// Nothing to show: no frame and no sound.
    Empty,
    /// The external decoder could not be started.
    NoDecoder(String),
    /// The external decoder ended before the media did, or failed.
    Decoder(String),
    /// The external decoder gave nothing for too long.
    Stuck,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Open(why) => write!(f, "Cannot open the media: {why}"),
            Error::FileTooLarge { limit } => {
                write!(f, "The file is larger than {} MiB", limit >> 20)
            }
            Error::NotGif => f.write_str("Choose a GIF video file"),
            Error::TooLarge { limit } => {
                write!(f, "Video dimensions exceed {} × {}", limit[0], limit[1])
            }
            Error::TooManyFrames { limit } => write!(f, "Video exceeds {limit} frames"),
            Error::Decode(why) => write!(f, "Cannot decode the video: {why}"),
            Error::Empty => f.write_str("The video source has no readable frames"),
            Error::NoDecoder(why) => write!(f, "FFmpeg is required for standard video: {why}"),
            Error::Decoder(why) => write!(f, "The video decoder stopped: {why}"),
            Error::Stuck => f.write_str("The video decoder stopped answering"),
        }
    }
}

impl std::error::Error for Error {}
