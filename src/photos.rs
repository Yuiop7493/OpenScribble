//! Photos: decoded the right way up, and shrunk for the screen.

use std::io::Cursor;
use std::path::Path;

use iced::widget::image::Handle;
use image::{DynamicImage, ImageDecoder, ImageReader};

use crate::crypto::MasterKey;

/// Longest side of a photo kept in memory for the visual view: a
/// 12-megapixel photo then takes about 4 MB instead of 48.
const MAX_SIDE: u32 = 1200;

/// Decodes a photo and turns it the right way up: phones often store photos
/// sideways with a "rotate me" tag (EXIF).
pub fn decode_upright(bytes: &[u8]) -> image::ImageResult<DynamicImage> {
    let mut decoder = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()?
        .into_decoder()?;
    let orientation = decoder.orientation()?;
    let mut image = DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);
    Ok(image)
}

/// The photos linked in a note, ready to draw: decrypted with `key` when
/// locked, shrunk to `MAX_SIDE`. Photos that can't be read are left out.
pub fn load_for_display(
    folder: &Path,
    links: &[String],
    key: Option<&MasterKey>,
) -> Vec<(String, Handle)> {
    links
        .iter()
        .filter_map(|link| {
            let bytes = std::fs::read(folder.join(link)).ok()?;
            let bytes = if link.ends_with(".age") {
                key?.decrypt(&bytes).ok()?
            } else {
                bytes
            };
            let mut image = decode_upright(&bytes).ok()?;
            if image.width() > MAX_SIDE || image.height() > MAX_SIDE {
                image = image.thumbnail(MAX_SIDE, MAX_SIDE);
            }
            let rgba = image.to_rgba8();
            let handle = Handle::from_rgba(rgba.width(), rgba.height(), rgba.into_raw());
            Some((link.clone(), handle))
        })
        .collect()
}
