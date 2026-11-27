//! Text recognition in photos with PaddleOCR (PP-OCRv6) models, run on this
//! computer through ONNX Runtime. The models download once (about 30 MB);
//! photos never leave the machine.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use image::{DynamicImage, ImageDecoder, ImageReader, RgbImage};
use oar_ocr::prelude::{OAROCRBuilder, PpOcrV6Size};

/// Files of the PP-OCRv6 "small" models: Latin, Greek, Chinese and Japanese.
const MODEL_FILES: [&str; 3] = [
    "pp-ocrv6_small_det.onnx",
    "pp-ocrv6_small_rec.onnx",
    "ppocrv6_dict.txt",
];

#[cfg(windows)]
const RUNTIME_FILE: &str = "onnxruntime.dll";
#[cfg(target_os = "macos")]
const RUNTIME_FILE: &str = "libonnxruntime.dylib";
#[cfg(all(unix, not(target_os = "macos")))]
const RUNTIME_FILE: &str = "libonnxruntime.so";

static RUNTIME_LOADED: AtomicBool = AtomicBool::new(false);

/// Where the models are kept: the app's data folder.
pub fn models_dir() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_default()
        .join("openscribble")
        .join("models")
}

/// Points the OCR library at our models folder. Must run first thing in
/// `main`, while the program still has a single thread.
pub fn use_app_folder_for_models() {
    if std::env::var_os("OAR_HOME").is_none() {
        // SAFETY: called at the start of `main`, before any thread exists.
        unsafe { std::env::set_var("OAR_HOME", models_dir()) };
    }
}

/// True once the models have been downloaded.
pub fn models_ready() -> bool {
    let dir = std::env::var_os("OAR_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(models_dir);
    MODEL_FILES.iter().all(|name| dir.join(name).exists())
}

/// The text in the photo at `path`: words on the same line joined by spaces,
/// one line of text per line.
pub fn read_text(path: &Path) -> Result<String, String> {
    let image = load_upright(path).map_err(|error| error.to_string())?;
    load_runtime()?;
    // Built for each photo (0.2 s) and dropped right after: while loaded the
    // models take about 200 MB of RAM, and dropping them gives it back.
    let engine = OAROCRBuilder::pp_ocrv6(PpOcrV6Size::Small)
        .build()
        .map_err(|error| error.to_string())?;
    let pages = engine
        .predict_with_rows(vec![image])
        .map_err(|error| error.to_string())?;
    match pages.first() {
        Some(page) => page
            .page
            .text_by_rows(&page.row_ids)
            .map_err(|error| error.to_string()),
        None => Ok(String::new()),
    }
}

/// Phone photos are often stored sideways with a "rotate me" tag (EXIF):
/// apply it, or the text would be read sideways.
fn load_upright(path: &Path) -> image::ImageResult<RgbImage> {
    let mut decoder = ImageReader::open(path)?
        .with_guessed_format()?
        .into_decoder()?;
    let orientation = decoder.orientation()?;
    let mut image = DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);
    Ok(image.to_rgb8())
}

/// Loads ONNX Runtime once: from `ORT_DYLIB_PATH` if set, else the copy next
/// to the program, else the system's.
fn load_runtime() -> Result<(), String> {
    if RUNTIME_LOADED.load(Ordering::Acquire) {
        return Ok(());
    }
    let path = match std::env::var_os("ORT_DYLIB_PATH") {
        Some(path) => PathBuf::from(path),
        None => std::env::current_exe()
            .ok()
            .and_then(|exe| Some(exe.parent()?.join(RUNTIME_FILE)))
            .filter(|path| path.exists())
            .unwrap_or_else(|| PathBuf::from(RUNTIME_FILE)),
    };
    drop(ort::init_from(&path).map_err(|error| format!("{}: {error}", path.display()))?);
    RUNTIME_LOADED.store(true, Ordering::Release);
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::time::Instant;

    /// Needs ONNX Runtime (`ORT_DYLIB_PATH`) and downloads the models the
    /// first time: `cargo test --release -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn reads_text_in_photos() {
        for (file, expected) in [
            ("tests/fixtures/ocr-clean.png", ["città", "Grüße", "12,50"]),
            ("tests/fixtures/ocr-photo.jpg", ["città", "Grüße", "12,50"]),
        ] {
            let start = Instant::now();
            let text = super::read_text(Path::new(file)).unwrap();
            println!(
                "--- {file} ({:.2} s)\n{text}",
                start.elapsed().as_secs_f32()
            );
            for word in expected {
                assert!(text.contains(word), "{word:?} not found in {file}");
            }
        }
    }
}
