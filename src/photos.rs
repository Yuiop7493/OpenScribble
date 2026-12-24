//! Photos: decoded the right way up, and shrunk for the screen.

use std::io::Cursor;

use iced::widget::image::Handle;
use image::{DynamicImage, ImageDecoder, ImageReader};

/// Longest side of a photo kept in memory for the preview: a 12-megapixel
/// photo then takes about 4 MB instead of 48.
const MAX_SIDE: u32 = 1200;

/// Height of a photo shown small: twice `PHOTO_HEIGHT`, for sharp screens.
const SMALL_HEIGHT: u32 = 280;

/// A photo ready to draw. The small one is there because shrinking the big
/// one while drawing leaves it jagged.
#[derive(Debug, Clone)]
pub struct Picture {
    pub big: Handle,
    pub small: Handle,
}

/// `image` in at most this size.
fn handle(image: &DynamicImage, width: u32, height: u32) -> Handle {
    let rgba = if image.width() > width || image.height() > height {
        image.thumbnail(width, height).to_rgba8()
    } else {
        image.to_rgba8()
    };
    Handle::from_rgba(rgba.width(), rgba.height(), rgba.into_raw())
}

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

/// A note's photos (link and file content), ready to draw. Photos that can't
/// be decoded are left out.
pub fn load_for_display(photos: Vec<(String, Vec<u8>)>) -> Vec<(String, Picture)> {
    photos
        .into_iter()
        .filter_map(|(link, bytes)| {
            let image = decode_upright(&bytes).ok()?;
            let big = handle(&image, MAX_SIDE, MAX_SIDE);
            let small = handle(&image, MAX_SIDE, SMALL_HEIGHT);
            Some((link, Picture { big, small }))
        })
        .collect()
}
