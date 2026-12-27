//! Photos: decoded the right way up, and shrunk for the screen.

use std::borrow::Cow;
use std::io::{self, Cursor};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use iced::widget::image::Handle;
use image::codecs::bmp::BmpDecoder;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader};

/// Longest side of a photo kept in memory for the preview: a 12-megapixel
/// photo then takes about 4 MB instead of 48.
const MAX_SIDE: u32 = 1200;

/// Height of a photo shown small: twice `PHOTO_HEIGHT`, for sharp screens.
const SMALL_HEIGHT: u32 = 280;

/// A photo on its way to a note.
#[derive(Debug, Clone)]
pub enum Photo {
    File(PathBuf),
    /// From the clipboard, a PNG. Never on the disk in the clear if the note is
    /// a locked one.
    Copied(Arc<[u8]>),
}

impl Photo {
    /// What gives a name to its copy.
    pub fn path(&self) -> &Path {
        match self {
            Photo::File(path) => path,
            Photo::Copied(_) => Path::new("photo.png"),
        }
    }

    pub fn read(&self) -> io::Result<Cow<'_, [u8]>> {
        match self {
            Photo::File(path) => std::fs::read(path).map(Cow::Owned),
            Photo::Copied(bytes) => Ok(Cow::Borrowed(bytes)),
        }
    }
}

/// A PNG of a picture as the clipboard of Windows has it. Without transparency:
/// some programs leave zeros there, as if nothing could be seen.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn png_from_dib(dib: &[u8]) -> image::ImageResult<Vec<u8>> {
    let decoder = BmpDecoder::new_without_file_header(Cursor::new(dib))?;
    let picture = DynamicImage::from_decoder(decoder)?.to_rgb8();
    let mut png = Vec::new();
    picture.write_to(&mut Cursor::new(&mut png), ImageFormat::Png)?;
    Ok(png)
}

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

/// 24 and 32 bits, also with the masks that say where the colours are, as
/// Windows makes them from other formats; rows go from the bottom up.
#[cfg(test)]
#[test]
fn pictures_of_windows_become_png() {
    let dib = |bits: u16, compression: u32, rest: &[u8]| {
        let mut dib = Vec::new();
        for number in [40u32, 1, 2] {
            dib.extend(number.to_le_bytes());
        }
        dib.extend([1u16, bits].into_iter().flat_map(u16::to_le_bytes));
        dib.extend([compression, 8, 0, 0, 0, 0].into_iter().flat_map(u32::to_le_bytes));
        dib.extend(rest);
        dib
    };
    let masks = [0xff0000u32, 0xff00, 0xff].map(u32::to_le_bytes).concat();
    let pixels = [0, 0, 255, 0, 255, 0, 0, 0];
    for dib in [
        dib(24, 0, &pixels),
        dib(32, 0, &pixels),
        dib(32, 3, &[&masks[..], &pixels].concat()),
    ] {
        let picture = decode_upright(&png_from_dib(&dib).unwrap()).unwrap();
        assert!(!picture.color().has_alpha());
        let rgb = picture.to_rgb8();
        assert_eq!((rgb.dimensions(), rgb.into_raw()), ((1, 2), vec![0, 0, 255, 255, 0, 0]));
    }
    assert!(png_from_dib(b"not a picture").is_err());
}
