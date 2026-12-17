//! Pictures for faces: what kind a local picture is, and whether it decodes, before the Cell
//! keeps a copy of it.

use std::io::Cursor;

/// The kinds of picture a face takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PictureKind {
    Png,
    Jpeg,
    Webp,
}

impl PictureKind {
    /// The file extension of this kind.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Webp => "webp",
        }
    }

    fn format(self) -> image::ImageFormat {
        match self {
            Self::Png => image::ImageFormat::Png,
            Self::Jpeg => image::ImageFormat::Jpeg,
            Self::Webp => image::ImageFormat::WebP,
        }
    }
}

/// The kind of picture `bytes` say they are, from their first bytes alone, when it is a PNG,
/// JPEG or WebP picture.
pub fn picture_kind(bytes: &[u8]) -> Option<PictureKind> {
    match image::guess_format(bytes).ok()? {
        image::ImageFormat::Png => Some(PictureKind::Png),
        image::ImageFormat::Jpeg => Some(PictureKind::Jpeg),
        image::ImageFormat::WebP => Some(PictureKind::Webp),
        _ => None,
    }
}

/// The kind of `bytes` when they decode as a PNG, JPEG or WebP picture of at most 4096 by 4096
/// pixels; the reason, in words, otherwise. Decoding takes a moment: call it off the async
/// threads.
pub fn check_picture(bytes: &[u8]) -> Result<PictureKind, String> {
    let kind = picture_kind(bytes).ok_or("Choose a PNG, JPEG or WebP picture.")?;
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes), kind.format());
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    reader
        .decode()
        .map_err(|_| "The picture cannot be read, or it is larger than 4096 by 4096 pixels.")?;
    Ok(kind)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_known_by_its_kind_and_must_decode() {
        let mut png = Vec::new();
        image::RgbImage::new(2, 2)
            .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        assert_eq!(check_picture(&png), Ok(PictureKind::Png));
        assert_eq!(check_picture(&png).unwrap().extension(), "png");
        // The first bytes of a PNG with nothing after them say PNG, but do not decode.
        assert_eq!(picture_kind(&png[..16]), Some(PictureKind::Png));
        assert!(check_picture(&png[..16]).is_err());
        assert!(check_picture(b"GIF89a not a face").is_err());
    }
}
