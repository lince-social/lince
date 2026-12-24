use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    Open(String),
    FileTooLarge { limit: u64 },
    NotGif,
    TooLarge { limit: [u32; 2] },
    TooManyFrames { limit: usize },
    Decode(String),
    Empty,
    NoDecoder(String),
    Decoder(String),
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
