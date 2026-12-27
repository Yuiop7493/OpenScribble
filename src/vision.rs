//! Makes the caption of a photo on this computer: `ocr` reads its text, and
//! SigLIP 2 says what can be seen in it. That model turns a photo and a word
//! into numbers that are alike if the photo shows that thing. Those of the
//! words are in the app (`packaging/things` made them), so only the half that
//! looks at photos is downloaded. Only in builds with the `ocr` feature.

use std::path::PathBuf;
use std::time::Duration;
use std::{io, thread};

use image::RgbImage;
use image::imageops::{self, FilterType};
use ort::session::Session;
use ort::value::Tensor;
use sha2::{Digest, Sha256};

use crate::captions::{self, Caption};
use crate::photos::{self, Photo};
use crate::settings::OcrModel;
use crate::{ocr, storage};

/// This version of the file, for ever.
const URL: &str = "https://huggingface.co/onnx-community/siglip2-base-patch16-224-ONNX/resolve/\
    dedd1e35000301332db9d8d769b3c0f9d5af72ad/onnx/vision_model_q4.onnx";
const SHA256: &str = "03e61be280fb24114facd87a1e1e6b2b654aad49845686da2f930c72740914aa";
const SIZE: u64 = 63_267_466;
const FILE: &str = "siglip2-base-patch16-224-vision-q4.onnx";
pub const MEGABYTES: u32 = 63;

/// The model looks at a square with this side, and gives this many numbers.
const SIDE: u32 = 224;
const NUMBERS: usize = 768;

/// For each line of `captions::THINGS` its numbers, one byte each.
const THINGS: &[u8] = include_bytes!("../assets/things/words.bin");

/// How alike a photo and a word have to be, and how much less than the first
/// word. Chosen on 40 pictures: what is under this is mostly wrong.
const ALIKE: f32 = 0.1;
const LESS: f32 = 0.025;
const MAX_THINGS: usize = 6;

fn file() -> PathBuf {
    ocr::models_home().join(FILE)
}

/// True once the model has been downloaded.
pub fn ready() -> bool {
    file().exists()
}

pub fn delete() -> io::Result<()> {
    storage::delete(&file())
}

pub fn download() -> Result<(), String> {
    if ready() {
        return Ok(());
    }
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(1800)))
        .timeout_connect(Some(Duration::from_secs(30)));
    let answer = config.build().new_agent().get(URL).call();
    let model = answer
        .and_then(|answer| {
            answer
                .into_body()
                .into_with_config()
                .limit(SIZE + 1)
                .read_to_vec()
        })
        .map_err(|error| error.to_string())?;
    let sha256: String = Sha256::digest(&model)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    if sha256 != SHA256 {
        return Err(format!("{URL}: SHA-256 {sha256}"));
    }
    storage::write_atomic(&file(), &model).map_err(|error| error.to_string())
}

/// A photo that can't be opened gets an empty caption. An error is about the
/// models: it would be the same with every photo.
// shortcut: it loads the models again for each photo, a third of a second.
// Keep them while there are others if somebody has thousands.
pub fn describe(photo: &Photo, model: OcrModel) -> Result<Caption, String> {
    let image = photo
        .read()
        .ok()
        .and_then(|bytes| photos::decode_upright(&bytes).ok());
    let Some(image) = image.map(|image| image.to_rgb8()) else {
        return Ok(Caption::default());
    };
    // The user is doing something else meanwhile.
    let threads = thread::available_parallelism().map_or(1, |all| (all.get() / 4).clamp(1, 2));
    let things = things_in(&image, threads)?;
    let mut text = ocr::text_in(image, model, Some(threads))?;
    // One or two letters are more likely a drawing.
    if text.chars().filter(|c| c.is_alphanumeric()).count() < 3 {
        text.clear();
    }
    Ok(Caption {
        stamp: String::new(),
        things,
        text,
    })
}

fn things_in(image: &RgbImage, threads: usize) -> Result<Vec<String>, String> {
    let numbers = numbers(image, threads).map_err(|error| error.to_string())?;
    let mut things: Vec<_> = captions::THINGS
        .lines()
        .zip(THINGS.as_chunks::<NUMBERS>().0)
        .map(|(line, word)| {
            let word = word.map(|byte| f32::from(byte.cast_signed()));
            (alike(&numbers, &word), captions::name(line))
        })
        .collect();
    things.sort_by(|a, b| b.0.total_cmp(&a.0));
    let least = ALIKE.max(things[0].0 - LESS);
    let things = things
        .into_iter()
        .take(MAX_THINGS)
        .take_while(|(alike, _)| *alike >= least);
    Ok(things.map(|(_, name)| name.to_owned()).collect())
}

/// The cosine of the angle between them.
fn alike(a: &[f32], b: &[f32]) -> f32 {
    let product = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f32>();
    product(a, b) / (product(a, a) * product(b, b)).sqrt()
}

fn numbers(image: &RgbImage, threads: usize) -> Result<Vec<f32>, Box<dyn std::error::Error>> {
    let environment = ocr::load_runtime()?;
    let builder = Session::builder(&environment)?.with_intra_threads(threads);
    let mut session = builder
        .map_err(|error| error.to_string())?
        .commit_from_file(file())?;
    // Red, green and blue one after the other, from -1 to 1.
    let small = imageops::resize(image, SIDE, SIDE, FilterType::Triangle);
    let colour = |nth: usize| {
        small
            .pixels()
            .map(move |pixel| f32::from(pixel[nth]) / 127.5 - 1.0)
    };
    let pixels: Vec<f32> = (0..3).flat_map(colour).collect();
    let input = Tensor::from_array(([1, 3, SIDE as usize, SIDE as usize], pixels))?;
    let output = session.run(ort::inputs!["pixel_values" => input])?;
    let (_, numbers) = output["pooler_output"].try_extract_tensor::<f32>()?;
    if numbers.len() != NUMBERS {
        return Err(format!("{} numbers", numbers.len()).into());
    }
    Ok(numbers.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_thing_has_its_numbers() {
        assert_eq!(THINGS.len(), captions::THINGS.lines().count() * NUMBERS);
    }

    /// Needs ONNX Runtime (`ORT_DYLIB_PATH`) and downloads the models the
    /// first time: `cargo test --release -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn photos_get_a_caption() {
        ocr::download(OcrModel::Small).unwrap();
        download().unwrap();
        for (file, thing, text) in [
            ("tests/fixtures/ocr-photo.jpg", "receipt", "12,50"),
            ("assets/openscribble.png", "", ""),
            ("Cargo.toml", "", ""),
        ] {
            let start = std::time::Instant::now();
            let caption = describe(&Photo::File(file.into()), OcrModel::Small).unwrap();
            println!(
                "--- {file} ({:.2} s)\n{caption:?}",
                start.elapsed().as_secs_f32()
            );
            assert!(thing.is_empty() || caption.things.iter().any(|other| other == thing));
            assert!(caption.text.contains(text));
        }
    }
}
